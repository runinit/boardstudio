//! Mechanical assembly resolution entrypoints (`resolve`, `resolve_accepted`).

use crate::geometry2d::same_ring;
use crate::model::*;

use crate::compilers;
use crate::construction;
use crate::gasket::shared::{GasketSpec, sanitized_nonneg};
use crate::mechanical::clearance;
use crate::mechanical::datums;
use crate::mechanical::inputs;
use crate::mechanical::joints;
use crate::mechanical::keepouts::{KeepoutKind, KeepoutMap};
use crate::mechanical::outline_prep;
use crate::mechanical::outline_prep::{PlacementGeometry, gasket_board_outline};
use crate::mechanical::part_geometry::{PartGeometry, resolve_battery_space};
use crate::mechanical::placement::ClosureProposalCache;
use crate::mechanical::ports;
use crate::mechanical::profiles::empty_assembly;
use crate::mechanical::stack::dimensions_are_valid;
use crate::mechanical::types::MechanicalResolver;
use crate::stages;
#[cfg(test)]
use boardstudio_core_mechanical_base::mechanical::battery_fit::solve_battery_fit;
use boardstudio_core_mechanical_base::mechanical::battery_fit::{
    BatteryBlockReason, BatteryFitContext, BatteryFitFinding, supports_flat_floor_pocket,
    violation_display_decimals,
};
use boardstudio_core_mechanical_base::mechanical::battery_under_controller::{
    UnderControllerMount, solve_placed_battery_fit,
};
use boardstudio_core_mechanical_base::mechanical::tilt::SlopedUnderside;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MechanicalStageTimings {
    pub outline_and_placement_ms: f64,
    pub compile_ms: f64,
    pub joints_and_ports_ms: f64,
    pub finalize_ms: f64,
    /// Sub-stages of `finalize_ms`, in execution order. Each is zero when its
    /// sub-stage did not run (for example after a case-preparation error).
    pub finalize_case_preparation_ms: f64,
    pub finalize_gasket_motion_ms: f64,
    pub finalize_manufacturing_checks_ms: f64,
    pub finalize_module_findings_ms: f64,
    pub finalize_mechanical_checks_ms: f64,
    pub finalize_descriptors_and_requirements_ms: f64,
    pub finalize_plate_ms: f64,
}

pub fn resolve(document: &ProjectDoc, contours: &[Contour]) -> MechanicalAssembly {
    resolve_inner(document, contours, None, || 0.0).0
}

/// Resolve a projected document with the accepted outline and project-owned proposals.
pub fn resolve_accepted(
    document: &ProjectDoc,
    contours: &[Contour],
    outline: Option<&CaseOutlineProjection>,
    proposals: &mut ClosureProposalCache,
) -> (MechanicalAssembly, Option<PreparedCaseAssemblyIR>) {
    let (assembly, prepared, _) =
        resolve_accepted_timed(document, contours, outline, proposals, || 0.0);
    (assembly, prepared)
}

/// Resolve a projected document with the accepted outline and project-owned proposals,
/// recording stage durations using the caller-provided monotonic clock in milliseconds.
pub fn resolve_accepted_timed(
    document: &ProjectDoc,
    contours: &[Contour],
    outline: Option<&CaseOutlineProjection>,
    proposals: &mut ClosureProposalCache,
    now_ms: impl Fn() -> f64,
) -> (
    MechanicalAssembly,
    Option<PreparedCaseAssemblyIR>,
    MechanicalStageTimings,
) {
    resolve_inner(
        document,
        contours,
        Some(AcceptedCase { outline, proposals }),
        now_ms,
    )
}

struct AcceptedCase<'a> {
    outline: Option<&'a CaseOutlineProjection>,
    proposals: &'a mut ClosureProposalCache,
}

/// Caller contours, replaced by the kernel fallback outline when the document
/// carries no board outline of its own. Returns the effective contours plus
/// the fallback finding to seed the assembly diagnostics with (emitted when a
/// fallback outline exists and either caller contours are empty or they match
/// the projected fallback).
fn effective_contours<'a>(
    document: &ProjectDoc,
    contours: &'a [Contour],
    fallback: &'a mut Vec<Contour>,
) -> (&'a [Contour], Vec<Finding>) {
    let mut diagnostics = Vec::new();
    let Some(config) = &document.mechanical else {
        return (contours, diagnostics);
    };
    if contours.is_empty()
        || (!document
            .boards
            .iter()
            .any(|board| board.id == config.board_id && !board.outline_ids.is_empty())
            && !document
                .board_outlines
                .iter()
                .any(|outline| outline.board_id == config.board_id))
    {
        *fallback = inputs::fallback_case_contours(document, &config.board_id);
        // `effective_document` can pass a fallback outline straight into `resolve`.
        // Match the transient rings against the kernel fallback before adding the warning.
        let projected_fallback = !contours.is_empty()
            && contours.len() == fallback.len()
            && contours
                .iter()
                .all(|given| fallback.iter().any(|derived| same_ring(given, derived)));
        if !fallback.is_empty() && (contours.is_empty() || projected_fallback) {
            diagnostics.push(inputs::fallback_contour_finding(&config.board_id));
        }
        if contours.is_empty() {
            return (fallback.as_slice(), diagnostics);
        }
    }
    (contours, diagnostics)
}

/// The gasket board outline resolved for a run, or the input contours when
/// no gasket outline replaces them. Owns the outline so `contours()` and
/// `base_board_contours()` can borrow from it without self-reference.
struct ResolvedOutline<'a> {
    outline: Option<outline_prep::GasketBoardOutline<'a>>,
    input: &'a [Contour],
    simplified: Option<Vec<Contour>>,
}

impl<'a> ResolvedOutline<'a> {
    fn contours(&self) -> &[Contour] {
        if let Some(simplified) = &self.simplified {
            return simplified.as_slice();
        }
        self.outline
            .as_ref()
            .map_or(self.input, |outline| outline.board_contours.as_ref())
    }

    fn base_board_contours(&self) -> Option<&[Contour]> {
        self.outline.as_ref().and_then(|outline| {
            let base = outline.base_board_contours.as_ref();
            (!base.is_empty()).then_some(base)
        })
    }
}

struct OutlineOutcome<'doc, 'a> {
    board: &'doc Board,
    frame_contours: Vec<Contour>,
    outline: ResolvedOutline<'a>,
}

/// Outline phase: speculative gasket outline, base-input validation, and
/// frame contours for the resolved (possibly gasket-replaced) contours.
/// Returns `None` when validation or outline resolution already reported
/// the failure on `resolver`.
fn resolve_outline<'doc, 'a>(
    resolver: &mut MechanicalResolver<'doc>,
    contours: &'a [Contour],
    accepted_outline: Option<(&'a CaseOutlineProjection, &'a [Contour])>,
    incompatible_switches: Vec<String>,
    simplify_xy_eps: Option<f64>,
) -> Option<OutlineOutcome<'doc, 'a>> {
    let document = resolver.document;
    let early_gbo = (!contours.is_empty() && dimensions_are_valid(resolver.config))
        .then(|| {
            document
                .boards
                .iter()
                .find(|board| board.id == resolver.config.board_id)
                .map(|board| {
                    gasket_board_outline(document, resolver.config, board, accepted_outline)
                })
        })
        .flatten();
    // Preserve diagnostic order (`frame-outline` before `validate_base_inputs`)
    // whenever `gasket_board_outline` does not supply replacement contours, while
    // avoiding a duplicate 200ms `expanded_outline` before replacement.
    let mut simplified_input = None;
    let mut frame_contours = match &early_gbo {
        Some(Ok(Some(_))) => Vec::new(),
        _ => {
            let frame_source = match simplify_xy_eps {
                Some(eps) => match crate::preview::simplify_contours_if_dense(contours, eps) {
                    std::borrow::Cow::Owned(simplified) => {
                        simplified_input.insert(simplified).as_slice()
                    }
                    std::borrow::Cow::Borrowed(orig) => orig,
                },
                None => contours,
            };
            resolver.resolve_frame_contours(frame_source)
        }
    };
    let board = resolver.validate_base_inputs(contours, incompatible_switches)?;
    let outline = match early_gbo
        .unwrap_or_else(|| gasket_board_outline(document, resolver.config, board, accepted_outline))
    {
        Ok(outline) => outline,
        Err(message) => {
            resolver.issue(
                "plate-base-outline",
                Severity::Error,
                &message,
                vec![board.id.clone()],
            );
            return None;
        }
    };
    let mut resolved = ResolvedOutline {
        outline,
        input: contours,
        simplified: simplified_input,
    };
    if resolved.outline.is_some() {
        if let Some(eps) = simplify_xy_eps
            && let std::borrow::Cow::Owned(simplified) =
                crate::preview::simplify_contours_if_dense(resolved.contours(), eps)
        {
            resolved.simplified = Some(simplified);
        }
        frame_contours = resolver.resolve_frame_contours(resolved.contours());
    }
    let monolithic_tray = compilers::is_monolithic_tray(resolver.config);
    let pcb_carrier_gasket = matches!(
        resolver.config.architecture,
        EnclosureArchitecture::Gasket {
            carrier: GasketCarrier::Pcb,
            ..
        }
    );
    if let Some(base) = resolved.base_board_contours()
        && (pcb_carrier_gasket || monolithic_tray)
    {
        resolver.result.plate_contours = base.to_vec();
    }
    Some(OutlineOutcome {
        board,
        frame_contours,
        outline: resolved,
    })
}

struct ResolvedBatteryAndDatums {
    datums: datums::EnclosureDatums,
    physical_z_band: (f64, f64),
    live_fit: LiveBatteryFitContext,
    foam_exclusions: Vec<Contour>,
    underside_tilt: Option<SlopedUnderside>,
    fit_findings: Vec<BatteryFitFinding>,
    under_controller_mount: Option<UnderControllerMount>,
}

/// Battery and datum phase: resolve the battery space, solve the canonical
/// enclosure datums against the occupied/component floor, and report
/// inconsistent datums. Returns the datums plus battery foam exclusions, or
/// `None` when battery resolution already reported the failure.
fn resolve_battery_and_datums(
    resolver: &mut MechanicalResolver<'_>,
    keepouts: &mut KeepoutMap,
    component_volumes: &[(String, CaseOpening)],
    floor_z: f64,
    contours: &[Contour],
    frame_contours: &[Contour],
    base_board_contours: Option<&[Contour]>,
) -> Option<ResolvedBatteryAndDatums> {
    let space = resolve_battery_space(resolver, contours)?;
    let foam_exclusions = space.foam_exclusions;
    let under_controller_mount = space.under_controller_mount;
    resolver.result.battery = resolver.config.battery.clone();
    let (occupied_floor_z, occupied_bands) =
        outline_prep::occupied_bands_and_floor(resolver.config, component_volumes);
    let has_tilt = SlopedUnderside::has_underside_tilt(&resolver.config.exterior_profile);
    let config = resolver.config;
    let min_pocket_floor_mm = crate::mechanical::dfm::bottom_rules(config)
        .map_or(1., |r| r.min_pocket_floor.0)
        .max(1.);
    let closures: Vec<_> = config
        .active_closure_mounts()
        .map(|m| m.mount.clone())
        .collect();
    let fit = solve_placed_battery_fit(
        &BatteryFitContext {
            config,
            nominal_floor_z: floor_z,
            occupied_floor_z,
            min_pocket_floor_mm,
            board_contours: contours,
            frame_bounds: None,
            base_board_contours,
            outer_contours: if frame_contours.is_empty() {
                contours
            } else {
                frame_contours
            },
            mounts: &config.mounts,
            closure_mounts: &closures,
            gasket_mode: GasketSpec::of(&config.architecture).is_some(),
            occupied_bands: &occupied_bands,
        },
        config.battery.as_ref(),
        keepouts,
        under_controller_mount.as_ref(),
    );
    let datums = fit.datums;
    let live = LiveBatteryFitContext {
        frame_bounds: fit.underside_tilt.map(|_| {
            crate::geometry2d::contour_bounds(if frame_contours.is_empty() {
                contours
            } else {
                frame_contours
            })
        }),
        nominal_floor_z: floor_z,
        occupied_floor_z,
        min_pocket_floor_mm,
        accepted_enclosure_height_mm: fit.enclosure_height_mm,
        accepted_floor_z: fit.floor_z,
        accepted_bottom_z: fit.bottom_z,
        accepted_top_z: fit.enclosure_top_z,
        base_board_contours: base_board_contours.map(<[_]>::to_vec),
        occupied_bands,
    };
    // A flat sheet or Sandwich bottom cannot sculpt a pocket under its floor,
    // so an enabled wedge or flat-floor recess is reported while the floor drops to fit.
    if let Some(battery) = resolver.config.battery.as_ref() {
        let unsupported_wedge = battery.recess_in_wedge
            && has_tilt
            && !SlopedUnderside::supports_wedge_recess(resolver.config);
        let unsupported_floor =
            battery.recess_in_floor && !has_tilt && !supports_flat_floor_pocket(resolver.config);
        if unsupported_wedge || unsupported_floor {
            let base_datums = datums::EnclosureDatums::solve(datums::DatumSolveInput {
                config: resolver.config,
                nominal_floor_z: floor_z,
                occupied_floor_z,
                battery_top_z: -resolver.config.pcb_thickness,
                battery_height: 0.0,
                wedge_gain_mm: 0.0,
                battery_sloped: false,
            });
            if datums.floor_z < base_datums.floor_z - 1e-6 {
                let (code, message) = if unsupported_wedge {
                    (
                        "battery-wedge-recess-unsupported",
                        "The battery is recessed into the typing wedge, but this bottom cannot carry a sculpted pocket; the flat floor drops to fit the cell.",
                    )
                } else {
                    (
                        "battery-floor-pocket-unsupported",
                        "Flat-floor battery recess is enabled, but this sheet or sandwich bottom cannot carry an interior floor pocket; the floor drops to fit the cell.",
                    )
                };
                resolver.issue(
                    code,
                    Severity::Info,
                    message,
                    vec!["battery".into(), "bottom".into()],
                );
            }
        }
    }
    if resolver.config.battery.is_some() {
        keepouts.set_battery_z_range(fit.collision_z_band.0, fit.collision_z_band.1);
    }
    if !resolver.result.generation_blocked
        && !resolver
            .result
            .diagnostics
            .iter()
            .any(|d| d.severity == Severity::Error)
        && !datums.is_valid()
    {
        resolver.issue(
            "dimensions",
            Severity::Error,
            "Resolved enclosure vertical datums are inconsistent; review plate, foam, battery, and gasket heights.",
            vec![],
        );
    }
    Some(ResolvedBatteryAndDatums {
        datums,
        physical_z_band: fit.physical_z_band,
        live_fit: live,
        foam_exclusions,
        underside_tilt: fit.underside_tilt,
        fit_findings: fit.findings,
        under_controller_mount,
    })
}

/// Mount-warning, component-clearance, and suspension-boss phase. Returns
/// the collected suspension bosses for the compile context.
fn check_mounts_clearances_and_bosses(
    resolver: &mut MechanicalResolver<'_>,
    seed_flags: &stages::ClosureSeedFlags,
    component_volumes: &[(String, CaseOpening)],
    pcb_reference_contours: Vec<Contour>,
    datums: &datums::EnclosureDatums,
    physical_z_band: (f64, f64),
    fit_findings: &[BatteryFitFinding],
) -> Vec<Mount> {
    if resolver.config.mounts.is_empty()
        && !resolver.config.architecture.is_gasket()
        && !seed_flags.sheet
        && !crate::mechanical::rules::integrated_plate_frame(resolver.config)
        && !seed_flags.precision_plate_mount
    {
        resolver.issue(
            "mounts",
            Severity::Warning,
            "No clear suspension mounting points are available; choose supported mounting locations before manufacturing.",
            vec![],
        );
    }
    let (battery_z, battery_height) =
        if resolver.config.battery.is_some() && physical_z_band.1 > physical_z_band.0 {
            (physical_z_band.0, physical_z_band.1 - physical_z_band.0)
        } else {
            (datums.battery_z, datums.battery_height)
        };
    resolver.check_component_clearances_and_pcb_with_gasket(
        component_volumes,
        pcb_reference_contours,
        (
            datums.pcb_bottom,
            battery_z,
            battery_height,
            datums.floor_z,
            datums.battery_gasket_clearance,
        ),
    );
    if resolver.config.battery.is_some() {
        let mut issue_unique = |code: &str, message: &str, targets: Vec<String>| {
            let full_id = format!("mechanical:{code}");
            if !resolver.result.diagnostics.iter().any(|d| d.id == full_id) {
                resolver.issue(code, Severity::Error, message, targets);
            }
        };
        for finding in fit_findings {
            match &finding.reason {
                BatteryBlockReason::UnknownObstacle {
                    owner_id, reason, ..
                } => {
                    let message = match reason {
                        UnknownObstacleReason::MissingGeometry => {
                            "Component has no 3D underside height; assign a profile or move battery."
                        }
                        UnknownObstacleReason::AmbiguousPurpose => {
                            "Component underside purpose is ambiguous; characterize it or move battery."
                        }
                        UnknownObstacleReason::UnverifiedAccess => {
                            "Module access geometry is unverified; qualify module or move battery."
                        }
                    };
                    let mut targets = Vec::new();
                    if !owner_id.is_empty() && owner_id != "battery" {
                        targets.push(owner_id.clone());
                    }
                    targets.push("battery".into());
                    issue_unique(
                        &format!("battery-unknown-obstacle:{owner_id}"),
                        message,
                        targets,
                    );
                }
                BatteryBlockReason::ObstacleIntersection(hit) => {
                    let suffix = if hit.owner_id.is_empty() {
                        "opening"
                    } else {
                        hit.owner_id.as_str()
                    };
                    let mut targets = Vec::new();
                    if !hit.owner_id.is_empty() && hit.owner_id != "battery" {
                        targets.push(hit.owner_id.clone());
                    }
                    targets.push("battery".into());
                    match hit.kind {
                        KeepoutKind::PortAccessCorridor => issue_unique(
                            &format!("battery-access-corridor:{suffix}"),
                            "Battery overlaps a protected port or underside access corridor.",
                            targets,
                        ),
                        KeepoutKind::ComponentBody | KeepoutKind::ModuleVolume => issue_unique(
                            &format!("component-battery:{suffix}"),
                            "Protected component clearance or underside access path intersects the battery space.",
                            targets,
                        ),
                        KeepoutKind::Stabilizer => issue_unique(
                            &format!("battery-stabilizer:{suffix}"),
                            "Battery overlaps a stabilizer footprint or motion clearance.",
                            targets,
                        ),
                        KeepoutKind::ExistingHardware => issue_unique(
                            &format!("battery-hardware:{suffix}"),
                            "Battery overlaps existing case hardware or utility footprint.",
                            targets,
                        ),
                        _ => issue_unique(
                            &format!("battery-obstacle:{suffix}"),
                            "Battery intersects a protected switch or case obstacle.",
                            targets,
                        ),
                    }
                }
                BatteryBlockReason::MountOverlap(mount_id) => {
                    issue_unique(
                        &format!("battery-mount:{mount_id}"),
                        "Mount overlaps the battery access or recessed pocket envelope.",
                        vec!["battery".into(), mount_id.clone()],
                    );
                }
                BatteryBlockReason::CableContainment => {
                    issue_unique(
                        "battery-cable-containment",
                        "Battery cable or recessed pocket clearance envelope crosses the assembly outline.",
                        vec!["battery".into()],
                    );
                }
                BatteryBlockReason::PocketContainment => {
                    issue_unique(
                        "battery-cable-containment",
                        "Recessed CNC battery pocket clearance envelope crosses the assembly outline.",
                        vec!["battery".into()],
                    );
                }
                _ => {}
            }
        }
    }
    resolver.collect_suspension_bosses(datums.pcb_bottom, datums.floor_z)
}

/// Compiler output carried from architecture compilation into the joint,
/// port, and finalization phases.
struct CompiledPhase {
    joints: Vec<joints::JointSpec>,
    extra_ports: Vec<ports::AutoPort>,
    outer_shell_contours: Vec<Contour>,
    structural_shell_contours: Vec<Contour>,
    live_gasket: Option<LiveGasketContext>,
    live_magnetic_shell: Option<LiveMagneticShell>,
}

/// Architecture-compilation phase: run the selected compiler plus
/// attachments and merge the compiled enclosure into `resolver.result`.
fn compile_architecture(
    resolver: &mut MechanicalResolver<'_>,
    ctx: &compilers::CompileContext<'_>,
) -> CompiledPhase {
    let mut compiled = compilers::select_compiler(resolver.config).compile(ctx);
    compilers::attachments::compile_attachments(ctx, &mut compiled);
    let extra_ports = std::mem::take(&mut compiled.extra_ports);
    resolver.result.case.bodies = compiled.bodies;
    resolver.result.stack.extend(compiled.stack);
    resolver.result.diagnostics.extend(compiled.diagnostics);
    resolver
        .result
        .generated_hardware
        .extend(compiled.generated_hardware);
    resolver
        .result
        .generated_materials
        .extend(compiled.generated_materials);
    if let Some(gasket) = compiled.gasket_outputs {
        resolver.result.gasket_supports = gasket.supports;
        resolver.result.gasket_tracks = gasket.tracks;
        resolver.result.closure_sites = gasket.closure_sites;
        resolver.result.magnetic_rails = gasket.magnetic_rails;
    }
    if let Some(suggested_mounts) = compiled.suggested_mounts {
        resolver.result.suggested_mounts = suggested_mounts;
    }
    if let Some(adjusted_plate) = compiled.plate_contours {
        resolver.result.plate_contours = adjusted_plate;
    }
    if let Some(nominal_plate) = compiled.nominal_plate_contours {
        resolver.result.nominal_plate_contours = nominal_plate;
    }
    resolver.result.generation_blocked |= compiled.generation_blocked;
    CompiledPhase {
        joints: compiled.joints,
        extra_ports,
        outer_shell_contours: compiled.outer_shell_contours,
        structural_shell_contours: compiled.structural_shell_contours,
        live_gasket: compiled.live_gasket,
        live_magnetic_shell: compiled.live_magnetic_shell,
    }
}

/// Joint, port, module-geometry, exact-shell, and sculpting phase. Returns
/// the compiled PCB requirements and optional sloped underside plane.
fn compile_joints_ports_and_modules(
    resolver: &mut MechanicalResolver<'_>,
    ctx: &compilers::CompileContext<'_>,
    compiled_phase: &mut CompiledPhase,
    modules: Vec<crate::model::ResolvedModule>,
) -> (Vec<joints::CompiledPcbRequirement>, Option<SlopedPlaneSpec>) {
    let mut compiled_joints = joints::compile_joints(
        &compiled_phase.joints,
        &resolver.result.case.bodies,
        resolver.config,
    );
    joints::apply_compiled_joints(&mut resolver.result.case.bodies, &compiled_joints);
    resolver
        .result
        .generated_hardware
        .extend(std::mem::take(&mut compiled_joints.hardware));
    for finding in std::mem::take(&mut compiled_joints.diagnostics) {
        if finding.severity == Severity::Error {
            resolver.result.generation_blocked = true;
        }
        resolver.result.diagnostics.push(finding);
    }
    if !resolver.result.generation_blocked {
        ports::apply_ports(
            &mut resolver.result.case.bodies,
            ctx.auto_openings,
            &compiled_phase.extra_ports,
            &resolver.config.attachments.port_inserts,
            resolver.config,
            &mut resolver.result.diagnostics,
        );
        compilers::top_windows::apply(
            resolver.document,
            resolver.config,
            &mut resolver.result.case.bodies,
            &mut resolver.result.diagnostics,
        );
        resolver.cut_component_plate_openings(ctx.component_volumes);
    }
    resolver.sync_plate_contours_from_openings();
    resolver.attach_module_case_geometry(modules);
    compilers::two_piece::relieve_alignment_lips(&mut resolver.result.case.bodies);
    let (battery_pose, battery_underside_plane) = compilers::sculpting::compile_sculpting(
        ctx,
        &mut resolver.result.case.bodies,
        &mut resolver.result.diagnostics,
    );
    resolver.result.battery_pose = battery_pose;
    (compiled_joints.pcb_requirements, battery_underside_plane)
}

/// Finalization phase: assembly preparation/DFM/descriptors, then plate
/// publication (fillet ops and exact-shell cavity-radius clearing) on both
/// the assembly bodies and the retained prepared IR. Fills the finalize
/// timing fields and returns the prepared IR.
#[allow(clippy::too_many_arguments)]
fn finalize_and_publish_plate(
    resolver: &mut MechanicalResolver<'_>,
    contours: &[Contour],
    pcb_requirements: &[joints::CompiledPcbRequirement],
    component_volumes: &[(String, CaseOpening)],
    part_volume_count: usize,
    auto_ports: &[ports::AutoPort],
    extra_ports: &[ports::AutoPort],
    retain_preparation: bool,
    now_ms: &impl Fn() -> f64,
    stage4_start: f64,
    timings: &mut MechanicalStageTimings,
) -> Option<PreparedCaseAssemblyIR> {
    let prepared = construction::finalize_assembly(
        resolver,
        contours,
        pcb_requirements,
        &component_volumes[..part_volume_count],
        auto_ports,
        extra_ports,
        retain_preparation,
        now_ms,
        timings,
    );
    // Publish the compiled plate after the nominal mount checks, which also
    // validate shell closure sites outside the clipped switch plate.
    let plate_start = now_ms();
    resolver.finalize_plate(component_volumes);
    let finalize_end = now_ms();
    timings.finalize_plate_ms = (finalize_end - plate_start).max(0.0);
    timings.finalize_ms = (finalize_end - stage4_start).max(0.0);
    prepared
}

#[allow(clippy::too_many_arguments)]
fn populate_live_placement(
    resolver: &mut MechanicalResolver<'_>,
    effective_contours: &[Contour],
    frame_contours: &[Contour],
    keepouts: &mut KeepoutMap,
    datums: Option<&datums::EnclosureDatums>,
    compiled_outer: Vec<Contour>,
    compiled_structural: Vec<Contour>,
    gasket: Option<LiveGasketContext>,
    magnetic_shell: Option<LiveMagneticShell>,
    battery_underside_plane: Option<SlopedPlaneSpec>,
    mut battery_fit: Option<LiveBatteryFitContext>,
    under_controller_mount: Option<&UnderControllerMount>,
) {
    let config = resolver.config;
    let gasket_spec = GasketSpec::of(&config.architecture);
    let bottom_contours = resolver
        .result
        .case
        .bodies
        .iter()
        .find(|entry| {
            entry.body.id == "bottom"
                && entry
                    .contours
                    .iter()
                    .any(|c| !c.hole && c.points.len() >= 3)
        })
        .map(|entry| entry.contours.clone());
    let (fallback_outer, fallback_gasket, fallback_shell) = match gasket_spec {
        Some(spec) if gasket.is_none() || compiled_outer.is_empty() => {
            let (outer, live_gasket, live_shell) = compilers::gasket::fallback_gasket_live_outputs(
                resolver.document,
                config,
                effective_contours,
                frame_contours,
                &resolver.result.stack,
                bottom_contours.as_deref(),
                spec,
            );
            (Some(outer), Some(live_gasket), live_shell)
        }
        _ => (None, None, None),
    };
    let outer_shell_contours = if !compiled_outer.is_empty() {
        compiled_outer
    } else {
        bottom_contours
            .clone()
            .or(fallback_outer)
            .unwrap_or_else(|| {
                if !frame_contours.is_empty() {
                    frame_contours
                } else {
                    effective_contours
                }
                .to_vec()
            })
    };
    // Wave 3G: preserve the structural skeleton directly from the compiler's
    // own outer (two-piece/gasket) or the frame (other arches). Never a lossy
    // inset of the shroud; empty only when no contours exist at all.
    let structural_shell_contours = if !compiled_structural.is_empty() {
        compiled_structural
    } else if !frame_contours.is_empty() {
        frame_contours.to_vec()
    } else if !outer_shell_contours.is_empty() {
        outer_shell_contours.clone()
    } else {
        effective_contours.to_vec()
    };
    let stack_bottom = resolver
        .result
        .stack
        .iter()
        .map(|l| l.z)
        .filter(|z| z.is_finite())
        .reduce(f64::min);
    let (pcb_bottom, plate_bottom, suspension_top, stack_range, battery_z_band) = match datums {
        Some(d) => {
            let bottom = stack_bottom.map_or(d.bottom_z, |z| z.min(d.bottom_z));
            let top = d.enclosure_top_for_config(config);
            let range = if bottom.is_finite() && top.is_finite() {
                (bottom, top)
            } else {
                keepouts.stack_range()
            };
            let battery_z_band =
                (d.battery_height.is_finite() && d.battery_height > 0.0 && d.battery_z.is_finite())
                    .then_some((d.battery_z, d.battery_z + d.battery_height));
            (
                d.pcb_bottom,
                d.plate_bottom,
                keepouts.suspension_top(),
                range,
                battery_z_band,
            )
        }
        None => (
            keepouts.pcb_bottom(),
            keepouts.plate_bottom(),
            keepouts.suspension_top(),
            keepouts.stack_range(),
            None,
        ),
    };
    let tray_driver_radius = config
        .architecture
        .is_tray()
        .then(|| {
            crate::mechanical::types::TRAY_PLATE_DRIVER_HOLE_MM / 2.0
                + crate::mechanical::dfm::minimum_web(config)
        })
        .filter(|r| r.is_finite() && *r > 0.0);
    let (travel_down, travel_up, settings_tolerance, raw_min_wall) = match gasket_spec {
        Some(s) => (
            sanitized_nonneg(s.compression.downward_travel_mm),
            sanitized_nonneg(s.compression.upward_travel_mm),
            sanitized_nonneg(s.compression.tolerance_mm),
            s.tuning.minimum_wall_mm,
        ),
        None => (
            0.0,
            0.0,
            sanitized_nonneg(GasketCompressionSpec::poron_default().tolerance_mm),
            GasketTuningSpec::default().minimum_wall_mm,
        ),
    };
    let minimum_wall = sanitized_nonneg(raw_min_wall) + settings_tolerance;
    let travel_tolerance = if gasket_spec.is_some() {
        settings_tolerance
    } else {
        0.0
    };

    let battery_underside_plane = battery_underside_plane.or_else(|| {
        if !SlopedUnderside::supports_wedge_recess(config) {
            return None;
        }
        // The wedge underside is the structural bottom tub, never the shroud.
        let wedge_contours = if structural_shell_contours.is_empty() {
            effective_contours
        } else {
            &structural_shell_contours
        };
        let floor_offset_mm = config.bottom_thickness.max(
            crate::mechanical::dfm::bottom_rules(config)
                .map_or(1.0, |rules| rules.min_pocket_floor.0)
                .max(1.0),
        );
        let plane = match datums {
            Some(d) => crate::mechanical::tilt::ResolvedUnderside::resolve(
                config,
                d,
                wedge_contours,
                d.bottom_z,
                d.floor_z,
                None,
                "bottom",
                &mut Vec::new(),
            )
            .map(|r| r.plane),
            None => {
                let (lo, hi) = crate::geometry2d::contour_bounds(wedge_contours);
                SlopedUnderside::from_tilt_angles(
                    config.exterior_profile.typing_angle_deg,
                    config.exterior_profile.tenting_angle_deg,
                    lo,
                    hi,
                    keepouts.stack_range().0,
                )
            }
        }?;
        Some(SlopedPlaneSpec {
            origin: plane.origin,
            normal: plane.normal,
            floor_offset_mm,
        })
    });

    // Shell construction can raise receiver roofs and lower gasket support
    // floors. Read the finished shell scalars, never wedge cutting stock or
    // accessories (weights may intentionally project beyond the shell).
    let mut low = f64::INFINITY;
    let mut high = f64::NEG_INFINITY;
    for ir in &resolver.result.case.bodies {
        if matches!(
            ir.body.role,
            BodyRole::Plate | BodyRole::BottomCase | BodyRole::TopCase | BodyRole::MidLayer
        ) && let Some((z, top)) = datums::body_z_span(ir)
        {
            low = low.min(ir.body.z.unwrap_or(z));
            high = high.max(top);
        }
    }
    if low.is_finite()
        && high.is_finite()
        && high > low
        && datums.is_some_and(datums::EnclosureDatums::is_valid)
        && let Some(live_fit) = battery_fit.as_mut()
    {
        let actual_height = high - low;
        live_fit.accepted_bottom_z = low;
        live_fit.accepted_top_z = high;
        live_fit.accepted_enclosure_height_mm = actual_height;
        resolver.result.enclosure_z_span = Some((low, high));
        resolver.result.enclosure_height_mm = Some(actual_height);
        if let Some(limit) = config.exterior_profile.max_height_mm
            && limit.is_finite()
            && limit > 0.0
            && actual_height > limit + 1e-6
        {
            let decimals = violation_display_decimals(actual_height, limit).max(2);
            let actual_text = format!("{actual_height:.decimals$}");
            let limit_text = format!("{limit:.decimals$}");
            resolver.issue(
                "enclosure-max-height",
                Severity::Error,
                &format!(
                    "Enclosure height {actual_text} mm exceeds the maximum height limit of {limit_text} mm."
                ),
                vec![],
            );
        }
        if let Some(battery) = config.battery.as_ref()
            && live_fit.frame_bounds.is_some()
        {
            let closures: Vec<_> = config
                .active_closure_mounts()
                .map(|m| m.mount.clone())
                .collect();
            let final_fit = solve_placed_battery_fit(
                &BatteryFitContext {
                    config,
                    nominal_floor_z: live_fit.nominal_floor_z,
                    occupied_floor_z: live_fit.occupied_floor_z,
                    min_pocket_floor_mm: live_fit.min_pocket_floor_mm,
                    board_contours: effective_contours,
                    frame_bounds: live_fit.frame_bounds,
                    base_board_contours: live_fit.base_board_contours.as_deref(),
                    outer_contours: &structural_shell_contours,
                    mounts: &config.mounts,
                    closure_mounts: &closures,
                    gasket_mode: gasket_spec.is_some(),
                    occupied_bands: &live_fit.occupied_bands,
                },
                Some(battery),
                keepouts,
                under_controller_mount,
            );
            keepouts
                .set_battery_z_range(final_fit.collision_z_band.0, final_fit.collision_z_band.1);
        }
    } else {
        battery_fit = None;
    }
    resolver.result.live_placement = Some(LivePlacementContext {
        battery_fit,
        effective_board_contours: effective_contours.to_vec(),
        outer_shell_contours,
        structural_shell_contours,
        keepouts: keepouts.to_live_keepouts(),
        datums: LiveStackDatums {
            pcb_bottom,
            plate_bottom,
            suspension_top,
            stack_range,
            battery_z_band,
            tray_driver_radius,
            clearance: sanitized_nonneg(config.clearance),
            minimum_wall,
            settings_tolerance,
            travel_down,
            travel_up,
            travel_tolerance,
        },
        closure_spec: gasket_spec.map(|spec| spec.closure.clone()),
        gasket: gasket.or(fallback_gasket),
        magnetic_shell: magnetic_shell.or(fallback_shell),
        battery_underside_plane,
    });
}

pub(crate) fn resolve_preview(
    document: &ProjectDoc,
    contours: &[Contour],
    accepted_outline: Option<&CaseOutlineProjection>,
    simplify_xy_eps: Option<f64>,
) -> MechanicalAssembly {
    resolve_pipeline(
        document,
        contours,
        accepted_outline,
        None,
        false,
        simplify_xy_eps,
        false,
        || 0.0,
    )
    .0
}

fn resolve_inner(
    document: &ProjectDoc,
    contours: &[Contour],
    accepted: Option<AcceptedCase<'_>>,
    now_ms: impl Fn() -> f64,
) -> (
    MechanicalAssembly,
    Option<PreparedCaseAssemblyIR>,
    MechanicalStageTimings,
) {
    let retain_preparation = accepted.is_some();
    let accepted_outline = accepted.as_ref().and_then(|case| case.outline);
    let proposals = accepted.map(|case| case.proposals);
    resolve_pipeline(
        document,
        contours,
        accepted_outline,
        proposals,
        retain_preparation,
        None,
        true,
        now_ms,
    )
}

#[allow(clippy::too_many_arguments)]
fn resolve_pipeline(
    document: &ProjectDoc,
    contours: &[Contour],
    accepted_outline: Option<&CaseOutlineProjection>,
    mut proposals: Option<&mut ClosureProposalCache>,
    retain_preparation: bool,
    simplify_xy_eps: Option<f64>,
    run_finalize_and_live: bool,
    now_ms: impl Fn() -> f64,
) -> (
    MechanicalAssembly,
    Option<PreparedCaseAssemblyIR>,
    MechanicalStageTimings,
) {
    let stage1_start = now_ms();
    let stage1_only = || MechanicalStageTimings {
        outline_and_placement_ms: (now_ms() - stage1_start).max(0.0),
        ..Default::default()
    };
    let accepted_outline = accepted_outline.map(|outline| (outline, contours));
    let mut fallback = Vec::new();
    let (contours, diagnostics) = effective_contours(document, contours, &mut fallback);
    let mut result = empty_assembly(document.revision, contours);
    result.diagnostics = diagnostics;
    let Some(config) = &document.mechanical else {
        return (result, None, stage1_only());
    };
    let (mut effective_config, incompatible_switches) =
        stages::select_effective_config(document, config);
    let mut resolver = MechanicalResolver {
        document,
        config: &effective_config,
        result,
    };
    let Some(OutlineOutcome {
        board,
        frame_contours,
        outline: resolved_outline,
    }) = resolve_outline(
        &mut resolver,
        contours,
        accepted_outline,
        incompatible_switches,
        simplify_xy_eps,
    )
    else {
        if run_finalize_and_live {
            let mut keepouts = KeepoutMap::from_configuration(resolver.config);
            let fallback_frame =
                if crate::mechanical::stack::frame_dimensions_are_valid(resolver.config) {
                    crate::mechanical::types::expanded_outline(
                        contours,
                        resolver.config.wall_thickness + resolver.config.clearance,
                        resolver.document.revision,
                    )
                    .unwrap_or_else(|_| contours.to_vec())
                } else {
                    contours.to_vec()
                };
            populate_live_placement(
                &mut resolver,
                contours,
                &fallback_frame,
                &mut keepouts,
                None,
                Vec::new(),
                Vec::new(),
                None,
                None,
                None,
                None,
                None,
            );
        }
        return (resolver.result, None, stage1_only());
    };
    let contours = resolved_outline.contours();
    let base_board_contours = resolved_outline.base_board_contours();
    let base_keepouts = outline_prep::build_base_keepouts(&mut resolver, board, contours);
    let base_diagnostics = resolver.result.diagnostics.clone();
    let placement = outline_prep::apply_frame_ports(
        resolver.document,
        resolver.config,
        base_keepouts.clone(),
        &frame_contours,
        &mut resolver.result.diagnostics,
    );
    let (frame_contours, placement, floor_z) = stages::run_bezel_probe(
        &mut resolver,
        contours,
        frame_contours,
        placement,
        &base_keepouts,
        base_board_contours,
        base_diagnostics,
        proposals.as_deref_mut(),
    );
    let PlacementGeometry {
        mut keepouts,
        part_geometry:
            PartGeometry {
                pcb_reference_contours,
                component_volumes,
                component_volume_purposes: _,
                profile_openings,
                plate_foam_clearances,
                mut bottom_foam_clearances,
            },
        modules,
        part_volume_count,
        auto_openings,
        floor_z: _,
    } = placement;

    let mut result = resolver.result;
    stages::apply_automatic_battery(
        document,
        &mut effective_config,
        contours,
        base_board_contours,
        &frame_contours,
        floor_z,
        &component_volumes,
        &mut keepouts,
        &mut result.diagnostics,
    );
    let mut resolver = MechanicalResolver {
        document,
        config: &effective_config,
        result,
    };
    let Some(ResolvedBatteryAndDatums {
        datums,
        physical_z_band,
        live_fit,
        foam_exclusions,
        underside_tilt,
        fit_findings,
        under_controller_mount,
    }) = resolve_battery_and_datums(
        &mut resolver,
        &mut keepouts,
        &component_volumes,
        floor_z,
        contours,
        &frame_contours,
        base_board_contours,
    )
    else {
        if run_finalize_and_live {
            populate_live_placement(
                &mut resolver,
                contours,
                &frame_contours,
                &mut keepouts,
                None,
                Vec::new(),
                Vec::new(),
                None,
                None,
                None,
                None,
                None,
            );
        }
        return (resolver.result, None, stage1_only());
    };
    let mut result = resolver.result;
    let seed_flags = stages::seed_closure_and_suspension_mounts(
        document,
        &mut effective_config,
        &mut result,
        &mut keepouts,
        contours,
        &datums,
        proposals,
    );
    let precision_plate_mount = seed_flags.precision_plate_mount;
    if !precision_plate_mount
        && let Some(finding) = clearance::unsaved_pcb_holes(document, &effective_config, contours)
    {
        result.diagnostics.push(finding);
    }
    let mut resolver = MechanicalResolver {
        document,
        config: &effective_config,
        result,
    };
    let suspension_bosses = check_mounts_clearances_and_bosses(
        &mut resolver,
        &seed_flags,
        &component_volumes,
        pcb_reference_contours,
        &datums,
        physical_z_band,
        &fit_findings,
    );
    let plate_contours = resolver.result.plate_contours.clone();
    let plate_foam_contours = resolver.resolve_foam(
        &plate_contours,
        &plate_foam_clearances,
        "plate-foam-clearance",
        "plate-foam",
        resolver.config.plate_foam_thickness,
    );
    bottom_foam_clearances.extend(foam_exclusions);
    let bottom_foam_contours = resolver.resolve_foam(
        contours,
        &bottom_foam_clearances,
        "bottom-foam-clearance",
        "bottom-foam",
        resolver.config.bottom_foam_thickness,
    );

    // Stage 2: Architecture Compilation.
    let stage2_start = now_ms();
    let outline_and_placement_ms = (stage2_start - stage1_start).max(0.0);
    let prior_blocked = resolver.result.generation_blocked
        || resolver
            .result
            .diagnostics
            .iter()
            .any(|d| d.severity == Severity::Error);
    let ctx = compilers::CompileContext {
        document,
        config: resolver.config,
        contours,
        plate_contours: &plate_contours,
        frame_contours: &frame_contours,
        plate_foam_contours: &plate_foam_contours,
        bottom_foam_contours: &bottom_foam_contours,
        profile_openings: &profile_openings,
        auto_openings: &auto_openings,
        component_volumes: &component_volumes,
        keepouts: &keepouts,
        datums: &datums,
        suspension_bosses: &suspension_bosses,
        battery_mount: under_controller_mount
            .as_ref()
            .and_then(|resolved| resolved.mount.as_ref()),
        prior_blocked,
        underside_tilt,
    };
    let mut compiled_phase = compile_architecture(&mut resolver, &ctx);

    // Stage 3: Joint Compilation, Ports, and Module Case Geometry.
    let stage3_start = now_ms();
    let compile_ms = (stage3_start - stage2_start).max(0.0);
    let (pcb_requirements, battery_underside_plane) =
        compile_joints_ports_and_modules(&mut resolver, &ctx, &mut compiled_phase, modules.modules);

    if !run_finalize_and_live {
        return (resolver.result, None, MechanicalStageTimings::default());
    }

    // Stage 4 & 5: Preparation, DFM, Descriptors, and Requirements.
    let stage4_start = now_ms();
    let mut timings = MechanicalStageTimings {
        outline_and_placement_ms,
        compile_ms,
        joints_and_ports_ms: (stage4_start - stage3_start).max(0.0),
        ..Default::default()
    };
    // Stage 3 skips all port cuts on an already blocked assembly. Its uncut
    // stock cannot diagnose a failed USB cut. Preserve the original finding.
    let (board_ports, fixed_ports) = if resolver.result.generation_blocked {
        (&[][..], &[][..])
    } else {
        (
            auto_openings.as_slice(),
            compiled_phase.extra_ports.as_slice(),
        )
    };
    let prepared = finalize_and_publish_plate(
        &mut resolver,
        contours,
        &pcb_requirements,
        &component_volumes,
        part_volume_count,
        board_ports,
        fixed_ports,
        retain_preparation,
        &now_ms,
        stage4_start,
        &mut timings,
    );
    populate_live_placement(
        &mut resolver,
        contours,
        &frame_contours,
        &mut keepouts,
        Some(&datums),
        compiled_phase.outer_shell_contours,
        compiled_phase.structural_shell_contours,
        compiled_phase.live_gasket,
        compiled_phase.live_magnetic_shell,
        battery_underside_plane,
        Some(live_fit),
        under_controller_mount.as_ref(),
    );
    let prepared = prepared.filter(|_| !resolver.result.generation_blocked);
    // Plate finalization updates separate contours and findings. The case IR
    // that finalization prepared is the one returned with the assembly.
    (resolver.result, prepared, timings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::*;

    #[test]
    fn live_placement_emits_gasket_and_magnetic_shell_across_styles_and_blocked_builds() {
        // 1. Plated Poron strip + Magnets (normal + early-blocked pocket depth).
        let (mut doc, contours) = rectangle_gasket_fixture();
        let mut cfg = doc.mechanical.clone().expect("mechanical config");
        cfg.architecture = EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Plate,
            plate_mode: PlateMode::Plated,
            compression: GasketCompressionSpec::poron_default(),
            closure: CaseClosureSpec::Magnets {
                diameter_mm: 3.0,
                depth_mm: 2.0,
                step_height_mm: 3.0,
                radial_clearance_mm: 0.15,
                min_per_half: 2,
            },
            tuning: GasketTuningSpec::default(),
            pad: GasketPadSpec::default(),
            two_piece: None,
        };
        doc.mechanical = Some(cfg.clone());
        let ok = resolve(&doc, &contours);
        assert!(!ok.generation_blocked, "{:?}", ok.diagnostics);
        let lp = ok.live_placement.as_ref().expect("live_placement emitted");
        assert!(!lp.outer_shell_contours.is_empty());
        assert!(!lp.effective_board_contours.is_empty());
        assert!(matches!(
            lp.closure_spec,
            Some(CaseClosureSpec::Magnets { .. })
        ));
        let gasket = lp.gasket.as_ref().expect("gasket context");
        assert_eq!(gasket.style, GasketStyle::PoronStrip);
        assert!(gasket.upper_z_band.is_some());
        assert!(gasket.tadpole_stem.is_none());
        assert!(gasket.tower.is_some());
        let shell = lp.magnetic_shell.as_ref().expect("magnetic shell");
        assert!(shell.floor < shell.seam && shell.seam < shell.roof);
        assert!(!shell.step_interior.is_empty());
        assert!(!shell.top_cutouts.is_empty());
        assert_close(shell.magnet_pocket_radius.expect("pocket radius"), 1.55);
        assert!(shell.lower_pocket.is_some() && shell.upper_pocket.is_some());
        assert!(!shell.lower_bar_rounded && !shell.upper_bar_rounded);

        // Early block during build_case (excessive magnet depth) still emits full magnetic shell.
        if let EnclosureArchitecture::Gasket {
            closure: CaseClosureSpec::Magnets { depth_mm, .. },
            ..
        } = &mut cfg.architecture
        {
            *depth_mm = 50.0;
        }
        doc.mechanical = Some(cfg.clone());
        let blocked = resolve(&doc, &contours);
        assert!(blocked.generation_blocked);
        let blocked_lp = blocked
            .live_placement
            .as_ref()
            .expect("blocked build still emits live_placement");
        let blocked_shell = blocked_lp
            .magnetic_shell
            .as_ref()
            .expect("blocked magnetic shell");
        assert!(
            blocked_shell.floor < blocked_shell.seam && blocked_shell.seam < blocked_shell.roof
        );
        assert!(!blocked_shell.step_interior.is_empty());
        assert!(blocked_shell.magnet_pocket_radius.is_some());
        assert!(blocked_shell.lower_pocket.is_some() && blocked_shell.upper_pocket.is_some());

        // 2. O-ring + MagneticRails (Auto CNC rounded) exposes gasket_grooves and no tower/upper pad.
        cfg.method = PlateMethod::Cnc;
        cfg.architecture = EnclosureArchitecture::Gasket {
            style: GasketStyle::ORing,
            carrier: GasketCarrier::Plate,
            plate_mode: PlateMode::Plated,
            compression: GasketCompressionSpec::poron_default(),
            closure: CaseClosureSpec::default_magnetic_rails(),
            tuning: GasketTuningSpec::default(),
            pad: GasketPadSpec::default(),
            two_piece: None,
        };
        doc.mechanical = Some(cfg.clone());
        let oring = resolve(&doc, &contours);
        let oring_lp = oring.live_placement.as_ref().expect("oring live_placement");
        let oring_gasket = oring_lp.gasket.as_ref().expect("oring gasket");
        assert_eq!(oring_gasket.style, GasketStyle::ORing);
        assert!(oring_gasket.upper_z_band.is_none());
        assert!(oring_gasket.tower.is_none());
        let oring_shell = oring_lp.magnetic_shell.as_ref().expect("oring shell");
        assert!(!oring_shell.gasket_grooves.is_empty());
        assert!(oring_shell.lower_bar_rounded && oring_shell.upper_bar_rounded);

        // 3. Tadpole emits tadpole_stem explosion group and band.
        cfg.architecture = EnclosureArchitecture::Gasket {
            style: GasketStyle::Tadpole,
            carrier: GasketCarrier::Plate,
            plate_mode: PlateMode::Plated,
            compression: GasketCompressionSpec::poron_default(),
            closure: CaseClosureSpec::default_screws(),
            tuning: GasketTuningSpec::default(),
            pad: GasketPadSpec::default(),
            two_piece: None,
        };
        doc.mechanical = Some(cfg);
        let tadpole = resolve(&doc, &contours);
        let tadpole_gasket = tadpole
            .live_placement
            .as_ref()
            .and_then(|ctx| ctx.gasket.as_ref())
            .expect("tadpole gasket");
        let (stem_band, stem_group) = tadpole_gasket.tadpole_stem.expect("tadpole stem");
        assert!(stem_band.1 > stem_band.0);
        assert_eq!(stem_group, ExplosionGroup::Plate);

        // 4. Early-return blocked exit (resolve_outline failure with invalid wall thickness).
        let mut invalid_doc = doc.clone();
        invalid_doc
            .mechanical
            .as_mut()
            .expect("config")
            .wall_thickness = 0.0;
        let early_blocked = resolve(&invalid_doc, &contours);
        assert!(early_blocked.generation_blocked);
        assert!(early_blocked.live_placement.is_some());
    }

    #[test]
    fn live_placement_publishes_exact_battery_underside_plane_and_tray_datums() {
        let contours = vec![rectangle(0.0, 0.0, 100.0, 60.0)];
        let mut doc = switch_document(Vec::new(), Vec::new());
        let mut cfg = configuration("board");
        cfg.method = PlateMethod::Cnc;
        cfg.bottom_thickness = 2.0;
        cfg.exterior_profile = ExteriorProfileSpec {
            typing_angle_deg: 6.0,
            tenting_angle_deg: 3.0,
            ..ExteriorProfileSpec::default()
        };
        let mut cell = battery();
        cell.at = Vec2 { x: 50.0, y: 35.0 };
        cell.cable_exit = Vec2 { x: 65.0, y: 35.0 };
        cell.recess_in_wedge = true;
        cell.follow_underside = true;
        cfg.battery = Some(cell.clone());
        doc.mechanical = Some(cfg.clone());

        let tray = resolve(&doc, &contours);
        assert!(!tray.generation_blocked, "{:?}", tray.diagnostics);
        let lp = tray.live_placement.as_ref().expect("live_placement");
        assert!(lp.gasket.is_none());
        assert!(lp.magnetic_shell.is_none());
        assert!(lp.closure_spec.is_none());
        assert!(lp.datums.tray_driver_radius.is_some());
        assert!(lp.datums.battery_z_band.is_some());
        let spec = lp
            .battery_underside_plane
            .expect("sloped underside plane published");
        let plane = SlopedUnderside::from_plane(spec.origin, spec.normal).expect("valid plane");
        let floor_z = plane.height_at(cell.at) + spec.floor_offset_mm / plane.cos;
        let derived_pose = plane.battery_pose_on_floor(&cell, floor_z);
        let actual_pose = tray.battery_pose.expect("sloped battery_pose");
        assert_close(derived_pose.origin.x, actual_pose.origin.x);
        assert_close(derived_pose.origin.y, actual_pose.origin.y);
        assert_close(derived_pose.origin.z, actual_pose.origin.z);
        assert_close(derived_pose.z_axis.z, actual_pose.z_axis.z);

        // Sandwich cannot carry a sculpted wedge recess pocket -> battery_underside_plane is None.
        cfg.architecture = EnclosureArchitecture::Sandwich {
            layers: framed_sandwich_layers(),
        };
        doc.mechanical = Some(cfg);
        let sandwich = resolve(&doc, &contours);
        let sandwich_lp = sandwich
            .live_placement
            .as_ref()
            .expect("sandwich live_placement");
        assert!(sandwich_lp.battery_underside_plane.is_none());
    }
}

#[cfg(test)]
mod battery_pins {
    use super::*;
    use crate::test_support::*;
    use boardstudio_core_mechanical_base::mechanical::battery::*;
    #[test]
    fn battery_exact_baseline() {
        let mut cell = battery();
        cell.at = Vec2 { x: 50., y: 35. };
        cell.cable_exit = Vec2 { x: 66., y: 45. };
        cell.angle_deg = 37.;
        let plane = SlopedUnderside::from_tilt_angles(
            6.,
            3.,
            Vec2 { x: 2., y: 3. },
            Vec2 { x: 102., y: 63. },
            -8.,
        )
        .unwrap();
        let mut values = Vec::new();
        for p in sloped_battery_envelope(&cell, &plane, 0.2)
            .into_iter()
            .chain(effective_battery_keepout(&cell, Some(&plane), 0.2))
        {
            values.extend([p.x, p.y]);
        }
        let pose = plane.battery_pose_on_floor(&cell, -7.);
        for p in [pose.origin, pose.x_axis, pose.y_axis, pose.z_axis] {
            values.extend([p.x, p.y, p.z]);
        }
        values.push(plane.sloped_battery_wedge_gain(&cell, 2.));
        // Rigid spare foam, horizontal and sloped Tray, gasket, both Sandwich anchors, gasket travel.
        for i in 0..7 {
            let mut doc = switch_document(vec![], vec![]);
            let mut cfg = configuration("board");
            cfg.method = PlateMethod::Cnc;
            cfg.bottom_thickness = 2.;
            if i == 0 {
                cfg = rigid_configuration("board");
            }
            if i == 3 || i == 6 {
                cfg = rectangle_gasket_fixture().0.mechanical.unwrap();
            }
            if i == 1 || i == 2 || i == 6 {
                cfg.exterior_profile.typing_angle_deg = 6.;
                cfg.exterior_profile.tenting_angle_deg = 3.;
            }
            cell.recess_in_wedge = i == 1 || i == 2 || i == 6;
            cell.follow_underside = i == 2;
            if i == 0 {
                cfg.bottom_foam_thickness = 8.;
            }
            if i == 4 || i == 5 {
                let mut layers = framed_sandwich_layers();
                layers[1].thickness = 14.;
                if i == 5 {
                    layers.remove(2);
                    layers[0].thickness = 2.;
                }
                cfg.architecture = EnclosureArchitecture::Sandwich { layers };
            }
            cfg.battery = Some(cell.clone());
            doc.mechanical = Some(cfg);
            let a = resolve(&doc, &[rectangle(0., 0., 100., 60.)]);
            if let Some(p) = a.battery_pose {
                values.extend([p.origin.x, p.origin.y, p.origin.z]);
            }
            let lp = a.live_placement.unwrap();
            let (lo, hi) = lp.datums.battery_z_band.unwrap();
            values.extend([lo, hi]);
            for l in a.stack {
                values.extend([l.z, l.thickness]);
            }
        }
        // Freeze pre-extraction yaw, tilt, pose and compiler stack arithmetic exactly.
        assert_eq!(
            values,
            [
                31.792499697041837,
                34.04123368439701,
                44.006678039736954,
                17.832840228016927,
                68.13099900299763,
                35.80534232513476,
                68.51980050255654,
                36.58508695160687,
                56.30562215986143,
                52.793480407986976,
                32.18130119660075,
                34.82097831086912,
                31.792499697041837,
                34.04123368439701,
                44.006678039736954,
                17.832840228016927,
                68.13099900299763,
                35.80534232513476,
                68.51980050255654,
                36.58508695160687,
                67.81500239242149,
                44.93514332756452,
                66.37064633685657,
                46.851868551678024,
                56.30562215986143,
                52.793480407986976,
                32.18130119660075,
                34.82097831086912,
                50.15615009979919,
                35.31316031800195,
                -4.020478601929225,
                0.7975529422821886,
                0.5941730732881005,
                -0.1042480850490676,
                -0.6009992498281432,
                0.7975348021694577,
                -0.05232724944551673,
                0.05205003326639718,
                0.104386772667316,
                0.993173799356925,
                3.8191261319047456,
                -7.6,
                -1.5999999999999996,
                3.5,
                1.5,
                0.0,
                0.5,
                -1.6,
                1.6,
                -9.6,
                8.0,
                -7.6,
                6.0,
                -12.6,
                3.0,
                -7.6,
                -1.5999999999999996,
                3.5,
                1.5,
                0.0,
                1.0,
                -1.6,
                1.6,
                -2.1,
                0.5,
                -7.6,
                6.0,
                -5.100306422922083,
                2.0,
                50.15615009979919,
                35.31316031800195,
                -6.666515168261956,
                -7.6,
                -1.5999999999999996,
                3.5,
                1.5,
                0.0,
                1.0,
                -1.6,
                1.6,
                -2.1,
                0.5,
                -7.6,
                6.0,
                -5.014219171724964,
                2.0,
                -7.6,
                -1.5999999999999996,
                5.0,
                1.5,
                -1.6,
                1.6,
                -7.6,
                6.0,
                -10.25,
                2.5,
                8.2,
                1.5,
                3.3,
                1.7,
                6.5,
                1.7,
                3.3,
                1.7,
                6.5,
                1.7,
                3.3,
                1.7,
                6.5,
                1.7,
                3.3,
                1.7,
                6.5,
                1.7,
                -7.6,
                -1.5999999999999996,
                -13.5,
                3.0,
                -10.5,
                14.0,
                3.5,
                1.5,
                5.0,
                3.0,
                -1.6,
                1.6,
                -7.6,
                -1.5999999999999996,
                -9.6,
                2.0,
                -7.6,
                14.0,
                6.4,
                3.0,
                -1.6,
                1.6,
                -7.75,
                -1.75,
                5.0,
                1.5,
                -1.6,
                1.6,
                -7.75,
                6.0,
                -5.435282393824648,
                2.5,
                8.2,
                6.0,
                3.3,
                1.7,
                6.5,
                1.7,
                3.3,
                1.7,
                6.5,
                1.7,
                3.3,
                1.7,
                6.5,
                1.7,
                3.3,
                1.7,
                6.5,
                1.7
            ]
        );
    }
}

#[cfg(test)]
mod exterior_tests {
    use super::*;
    use crate::test_support::*;
    #[test]
    fn battery_fit_matches_compiled_shell_extents() {
        let mut errors = vec![];
        for i in 0..6 {
            for (tilt, recess, follow, chin) in [
                (false, false, false, None),
                (true, false, false, None),
                (true, true, false, None),
                (true, true, true, Some(12.)),
            ] {
                let mut cfg = configuration("board");
                match i {
                    1 => {
                        cfg.architecture = EnclosureArchitecture::TwoPiece {
                            spec: two_piece_spec(6., None, None),
                        }
                    }
                    2 => cfg = rectangle_gasket_fixture().0.mechanical.unwrap(),
                    3 => cfg = rigid_configuration("board"),
                    4 | 5 => {
                        let mut layers = framed_sandwich_layers();
                        layers[1].thickness = 14.;
                        if i == 5 {
                            layers.remove(2);
                            layers[0].thickness = cfg.bottom_thickness;
                        }
                        cfg.architecture = EnclosureArchitecture::Sandwich { layers };
                    }
                    _ => {}
                }
                if tilt {
                    cfg.exterior_profile.typing_angle_deg = 6.;
                    cfg.exterior_profile.tenting_angle_deg = 3.;
                    cfg.exterior_profile.front_chin_height_mm = chin;
                }
                let mut cell = battery();
                cell.at = Vec2 { x: 50., y: 35. };
                cell.angle_deg = 37.;
                cell.cable_exit = Vec2 { x: 66., y: 45. };
                cell.recess_in_wedge = recess;
                cell.follow_underside = follow;
                cfg.battery = Some(cell.clone());
                let mut doc = switch_document(vec![], vec![]);
                doc.mechanical = Some(cfg.clone());
                let a = resolve(&doc, &[rectangle(0., 0., 100., 60.)]);
                let lp = a.live_placement.as_ref().unwrap();
                let live = lp.battery_fit.as_ref().unwrap();
                let fit = solve_battery_fit(
                    &BatteryFitContext {
                        config: &cfg,
                        nominal_floor_z: live.nominal_floor_z,
                        occupied_floor_z: live.occupied_floor_z,
                        min_pocket_floor_mm: live.min_pocket_floor_mm,
                        board_contours: &lp.effective_board_contours,
                        frame_bounds: live.frame_bounds,
                        base_board_contours: live.base_board_contours.as_deref(),
                        outer_contours: &lp.outer_shell_contours,
                        mounts: &[],
                        closure_mounts: &[],
                        gasket_mode: i == 2,
                        occupied_bands: &live.occupied_bands,
                    },
                    Some(&cell),
                    &KeepoutMap::from_configuration(&cfg),
                );
                let span = a.enclosure_z_span.unwrap();
                let actual = (fit.deepest_bottom_z, fit.enclosure_top_z);
                assert_eq!(live.accepted_floor_z, fit.floor_z);
                assert_eq!(fit.enclosure_height_mm, actual.1 - actual.0);
                if span != actual || fit.pose != a.battery_pose {
                    errors.push((
                        i,
                        (tilt, recess, follow),
                        span,
                        actual,
                        fit.pose.map(|p| p.origin.z),
                        a.battery_pose.map(|p| p.origin.z),
                    ));
                }
                assert_eq!(a.enclosure_height_mm, Some(span.1 - span.0));
                assert_eq!(live.accepted_enclosure_height_mm, span.1 - span.0);
                let wire = serde_json::to_value(live).unwrap();
                assert_eq!(
                    serde_json::from_value::<LiveBatteryFitContext>(wire).unwrap(),
                    *live
                );
            }
        }
        assert!(errors.is_empty(), "{errors:?}");
    }

    #[test]
    fn top_mount_unchanged_and_sw9_growth_match_battery_fit() {
        let board = [rectangle(0.0, 0.0, 140.0, 70.0)];
        let spec = two_piece_spec(8.0, None, None);
        let make_doc = |at_x: f64, with_sw9: bool| {
            let mut cfg = configuration("board");
            cfg.architecture = EnclosureArchitecture::TopMount {
                two_piece: spec.clone(),
            };
            let mut cell = battery();
            cell.at = Vec2 { x: at_x, y: 35.0 };
            cell.cable_exit = Vec2 {
                x: at_x + 14.0,
                y: 35.0,
            };
            cfg.battery = Some(cell);
            let mut doc = if with_sw9 {
                let mut sw9 = crate::test_support::switch_part(
                    "sw9",
                    "sw-def",
                    Some(serde_json::json!({ "hotswap": true })),
                );
                sw9.pose.at = Vec2 { x: 95.0, y: 35.0 };
                switch_document(
                    vec![sw9],
                    vec![crate::test_support::generator_definition(
                        "sw-def",
                        "ceoloide/switch_mx",
                        serde_json::json!({}),
                    )],
                )
            } else {
                switch_document(vec![], vec![])
            };
            doc.mechanical = Some(cfg);
            doc
        };

        let flush_doc = make_doc(30.0, true);
        let flush_assembly = resolve(&flush_doc, &board);
        let lp = flush_assembly.live_placement.as_ref().unwrap();
        let live = lp.battery_fit.as_ref().unwrap();
        let flush_cell = flush_doc
            .mechanical
            .as_ref()
            .unwrap()
            .battery
            .as_ref()
            .unwrap();
        let flush_keepouts = crate::mechanical::keepouts::KeepoutMap::from_configuration(
            flush_doc.mechanical.as_ref().unwrap(),
        );
        let flush_fit = solve_battery_fit(
            &BatteryFitContext {
                config: flush_doc.mechanical.as_ref().unwrap(),
                nominal_floor_z: live.nominal_floor_z,
                occupied_floor_z: live.occupied_floor_z,
                min_pocket_floor_mm: live.min_pocket_floor_mm,
                board_contours: &lp.effective_board_contours,
                frame_bounds: live.frame_bounds,
                base_board_contours: live.base_board_contours.as_deref(),
                outer_contours: &lp.outer_shell_contours,
                mounts: &[],
                closure_mounts: &[],
                gasket_mode: false,
                occupied_bands: &live.occupied_bands,
            },
            Some(flush_cell),
            &flush_keepouts,
        );
        assert!(
            (flush_fit.enclosure_height_mm - flush_assembly.enclosure_height_mm.unwrap()).abs()
                < 1e-6,
            "unchanged Top Mount pose delta must be 0.0 mm: live={} accepted={:?}",
            flush_fit.enclosure_height_mm,
            flush_assembly.enclosure_height_mm
        );
        assert!((flush_fit.enclosure_top_z - 10.0).abs() < 1e-6);

        let sw9_doc = make_doc(95.0, true);
        let sw9_assembly = resolve(&sw9_doc, &board);
        let sw9_cell = sw9_doc
            .mechanical
            .as_ref()
            .unwrap()
            .battery
            .as_ref()
            .unwrap();
        let mut sw9_map = KeepoutMap::from_configuration(sw9_doc.mechanical.as_ref().unwrap());
        let sw9_lp = sw9_assembly.live_placement.as_ref().unwrap();
        for k in &sw9_lp.keepouts {
            if k.kind == LiveKeepoutKind::HotswapSocket {
                sw9_map.add_with_z(
                    &k.owner,
                    crate::mechanical::keepouts::KeepoutKind::HotswapSocket,
                    k.points.clone(),
                    k.z_range,
                );
            }
        }
        let sw9_live = sw9_lp.battery_fit.as_ref().unwrap();
        let sw9_fit = solve_battery_fit(
            &BatteryFitContext {
                config: sw9_doc.mechanical.as_ref().unwrap(),
                nominal_floor_z: sw9_live.nominal_floor_z,
                occupied_floor_z: sw9_live.occupied_floor_z,
                min_pocket_floor_mm: sw9_live.min_pocket_floor_mm,
                board_contours: &sw9_lp.effective_board_contours,
                frame_bounds: sw9_live.frame_bounds,
                base_board_contours: sw9_live.base_board_contours.as_deref(),
                outer_contours: &sw9_lp.outer_shell_contours,
                mounts: &[],
                closure_mounts: &[],
                gasket_mode: false,
                occupied_bands: &sw9_live.occupied_bands,
            },
            Some(sw9_cell),
            &sw9_map,
        );
        assert!(
            (sw9_fit.enclosure_height_mm - sw9_assembly.enclosure_height_mm.unwrap()).abs() < 1e-6,
            "Top Mount under-SW9 growth must match compiler: live={} compiled={:?}",
            sw9_fit.enclosure_height_mm,
            sw9_assembly.enclosure_height_mm
        );
        assert!(sw9_fit.enclosure_height_mm > flush_fit.enclosure_height_mm + 1.0);
    }

    #[test]
    fn compound_tilt_notched_contour_matches_live_fit_exterior_height() {
        let notched = [Contour {
            points: vec![
                Vec2 { x: 0.0, y: 0.0 },
                Vec2 { x: 100.0, y: 0.0 },
                Vec2 { x: 100.0, y: 40.0 },
                Vec2 { x: 70.0, y: 40.0 },
                Vec2 { x: 70.0, y: 70.0 },
                Vec2 { x: 0.0, y: 70.0 },
            ],
            hole: false,
        }];
        let mut cfg = rigid_configuration("board");
        cfg.exterior_profile.typing_angle_deg = 6.0;
        cfg.exterior_profile.tenting_angle_deg = 4.0;
        let mut cell = battery();
        cell.at = Vec2 { x: 35.0, y: 20.0 };
        cell.cable_exit = Vec2 { x: 45.0, y: 20.0 };
        cell.recess_in_wedge = true;
        cell.follow_underside = false;
        cfg.battery = Some(cell.clone());
        let mut doc = switch_document(vec![], vec![]);
        doc.mechanical = Some(cfg.clone());
        let assembly = resolve(&doc, &notched);
        let lp = assembly.live_placement.as_ref().unwrap();
        let live = lp.battery_fit.as_ref().unwrap();
        let fit = solve_battery_fit(
            &BatteryFitContext {
                config: &cfg,
                nominal_floor_z: live.nominal_floor_z,
                occupied_floor_z: live.occupied_floor_z,
                min_pocket_floor_mm: live.min_pocket_floor_mm,
                board_contours: &lp.effective_board_contours,
                frame_bounds: live.frame_bounds,
                base_board_contours: live.base_board_contours.as_deref(),
                outer_contours: &lp.outer_shell_contours,
                mounts: &[],
                closure_mounts: &[],
                gasket_mode: false,
                occupied_bands: &live.occupied_bands,
            },
            Some(&cell),
            &KeepoutMap::from_configuration(&cfg),
        );
        let aabb_min = live
            .frame_bounds
            .and_then(|(lo, hi)| {
                SlopedUnderside::from_tilt_angles(6.0, 4.0, lo, hi, fit.bottom_z)
                    .map(|p| p.min_height_over_bounds(lo, hi))
            })
            .unwrap();
        assert!(
            fit.deepest_bottom_z > aabb_min + 0.5,
            "notched exterior deepest_bottom_z ({}) must be shallower than missing AABB corner ({aabb_min})",
            fit.deepest_bottom_z
        );
        assert!(
            (fit.enclosure_height_mm - assembly.enclosure_height_mm.unwrap()).abs() < 1e-6,
            "live height {} must match compiled height {:?}",
            fit.enclosure_height_mm,
            assembly.enclosure_height_mm
        );
    }

    #[test]
    fn gasket_pcb_carrier_recess_transition_matches_live_battery_fit() {
        let (mut doc, contours) = crate::test_support::rectangle_gasket_fixture();
        let cfg = doc.mechanical.as_mut().unwrap();
        cfg.exterior_profile.typing_angle_deg = 6.0;
        let EnclosureArchitecture::Gasket {
            carrier,
            compression,
            closure,
            ..
        } = &mut cfg.architecture
        else {
            panic!("expected gasket");
        };
        *carrier = GasketCarrier::Pcb;
        compression.free_thickness_mm = 4.0;
        compression.preload_ratio = 0.25;
        compression.max_compression_ratio = 0.6;
        compression.downward_travel_mm = 0.5;
        compression.tolerance_mm = 0.05;
        if let CaseClosureSpec::Screws { hardware, .. } = closure {
            hardware.screw_lengths = vec![8.0, 10.0, 12.0, 14.0, 15.0, 16.0, 18.0, 20.0];
        }
        // Thin battery initially classifies as recessed against base floor (-2.15), then
        // transitions to non-recessed under tower floor (-5.6), requiring re-solve to -5.90.
        let mut cell = battery();
        cell.at = Vec2 { x: 50.0, y: 30.0 };
        cell.cable_exit = Vec2 { x: 64.0, y: 30.0 };
        cell.size = Vec3 {
            x: 24.0,
            y: 12.0,
            z: 3.2,
        };
        cell.recess_in_wedge = true;
        cell.follow_underside = false;
        cfg.battery = Some(cell.clone());
        let cfg_clone = cfg.clone();

        let assembly = resolve(&doc, &contours);
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        let lp = assembly.live_placement.as_ref().unwrap();
        let live = lp.battery_fit.as_ref().unwrap();
        let closures: Vec<_> = cfg_clone
            .active_closure_mounts()
            .map(|m| m.mount.clone())
            .collect();
        let fit = solve_battery_fit(
            &BatteryFitContext {
                config: &cfg_clone,
                nominal_floor_z: live.nominal_floor_z,
                occupied_floor_z: live.occupied_floor_z,
                min_pocket_floor_mm: live.min_pocket_floor_mm,
                board_contours: &lp.effective_board_contours,
                frame_bounds: live.frame_bounds,
                base_board_contours: live.base_board_contours.as_deref(),
                outer_contours: &lp.outer_shell_contours,
                mounts: &cfg_clone.mounts,
                closure_mounts: &closures,
                gasket_mode: true,
                occupied_bands: &live.occupied_bands,
            },
            Some(&cell),
            &KeepoutMap::from_configuration(&cfg_clone),
        );
        assert!(fit.findings.is_empty(), "{:?}", fit.findings);
        assert!(
            (fit.floor_z - live.accepted_floor_z).abs() < 1e-4,
            "recess transition live floor {} vs accepted {}",
            fit.floor_z,
            live.accepted_floor_z
        );
        assert!(
            (fit.enclosure_height_mm - assembly.enclosure_height_mm.unwrap()).abs() < 1e-4,
            "recess transition live height {} vs compiled {:?}",
            fit.enclosure_height_mm,
            assembly.enclosure_height_mm
        );
    }

    #[test]
    fn phase_2a_obstacle_purpose_classification_and_gasket_parity() {
        let board = [rectangle(0.0, 0.0, 140.0, 70.0)];

        let make_part_def = |id: &str, kind: PartKind, z: f64, height: f64| {
            let mut def = definition(id, "custom", None);
            def.kind = kind;
            def.courtyard = rectangle(-4.0, -4.0, 4.0, 4.0).points;
            def.mechanical_profile = Some(MechanicalPartProfile {
                clearance_volumes: Some(vec![CaseOpening {
                    points: rectangle(-4.0, -4.0, 4.0, 4.0).points,
                    z,
                    height,
                }]),
                ..crate::test_support::profile(id)
            });
            def
        };

        // 1. Tall Passive with known 3D volume -> Stackable, battery lowers cleanly underneath.
        let passive_def = make_part_def("tall-passive", PartKind::Passive, -3.5, 1.9);
        let mut passive_part =
            part_full("R_tall", "tall-passive", "R1", 50.0, 35.0, 0.0, Side::Front);
        passive_part.side = Side::Front;
        let mut doc = switch_document(vec![passive_part], vec![passive_def]);
        let mut cfg = rigid_configuration("board");
        let mut cell = battery();
        cell.at = Vec2 { x: 50.0, y: 35.0 };
        cell.cable_exit = Vec2 { x: 65.0, y: 35.0 };
        cfg.battery = Some(cell.clone());
        doc.mechanical = Some(cfg);
        let passive_res = resolve(&doc, &board);
        assert!(
            !passive_res.generation_blocked,
            "battery should stack cleanly under tall passive: {:?}",
            passive_res.diagnostics
        );
        let lp = passive_res.live_placement.as_ref().unwrap();
        let r_keepout = lp
            .keepouts
            .iter()
            .find(|k| k.owner == "R_tall")
            .expect("R_tall keepout");
        assert_eq!(r_keepout.purpose, ObstaclePurpose::Stackable);
        assert!(
            !lp.keepouts.is_empty(),
            "keepouts preserved in live_placement"
        );
        let bat_band = lp.datums.battery_z_band.unwrap();
        assert!((bat_band.1 - (-3.5 - 0.3)).abs() < 1e-6, "{bat_band:?}");

        // 2. Shallow Encoder / Connector / input_profile / TopInterfaceFace::Bottom -> Protected.
        for (label, kind, has_input, bottom_face) in [
            ("enc", PartKind::Encoder, false, false),
            ("conn", PartKind::Connector, false, false),
            ("btn", PartKind::Passive, true, false),
            ("pinhole", PartKind::Passive, false, true),
        ] {
            let mut def = make_part_def(label, kind, -2.0, 0.4);
            if has_input {
                def.input_profile = Some(InputProfile {
                    press: Some(PressContacts {
                        row: "1".into(),
                        column: "2".into(),
                        independent: true,
                    }),
                    rotary: None,
                });
            }
            if bottom_face {
                def.top_interfaces.push(TopInterface {
                    id: "reset".into(),
                    label: "Reset".into(),
                    face: TopInterfaceFace::Bottom,
                    body: rectangle(-1.0, -1.0, 1.0, 1.0).points,
                    aperture: None,
                    z_bottom: 0.0,
                    height: 0.4,
                    max_proud_mm: 0.0,
                    recess: None,
                });
            }
            let p = part_full("P1", label, "P1", 50.0, 35.0, 0.0, Side::Front);
            let mut d = switch_document(vec![p], vec![def]);
            let mut c = rigid_configuration("board");
            c.battery = Some(cell.clone());
            d.mechanical = Some(c);
            let res = resolve(&d, &board);
            let keepout = res
                .live_placement
                .as_ref()
                .unwrap()
                .keepouts
                .iter()
                .find(|k| k.owner == "P1" && k.kind == LiveKeepoutKind::Component)
                .expect("P1 keepout");
            assert_eq!(
                keepout.purpose,
                ObstaclePurpose::Protected,
                "{label} must stay Protected even when shallow"
            );
            assert!(
                res.diagnostics
                    .iter()
                    .any(|f| f.id == "mechanical:component-battery:P1"),
                "{label} must collide with flush battery: {:?}",
                res.diagnostics
            );
        }

        // 3. Union of Stackable component body (underside_purpose: Stackable) + PortAccessCorridor (Protected):
        // clear under body, blocked at access corridor.
        let mut mcu_def = make_part_def("mcu-char", PartKind::Controller, -3.5, 1.9);
        let prof = mcu_def.mechanical_profile.as_mut().unwrap();
        prof.underside_purpose = Some(ObstaclePurpose::Stackable);
        prof.openings = Some(vec![CaseOpening {
            points: rectangle(17.0, -2.0, 24.0, 2.0).points,
            z: -7.0,
            height: 4.0,
        }]);
        let mut union_doc = switch_document(
            vec![part_full(
                "U1",
                "mcu-char",
                "U1",
                50.0,
                35.0,
                0.0,
                Side::Front,
            )],
            vec![mcu_def],
        );
        let mut union_cfg = rigid_configuration("board");
        union_cfg.battery = Some(cell.clone());
        union_doc.mechanical = Some(union_cfg);
        let union_ok = resolve(&union_doc, &board);
        let union_lp = union_ok.live_placement.as_ref().unwrap();
        let u1_body = union_lp
            .keepouts
            .iter()
            .find(|k| k.owner == "U1" && k.kind == LiveKeepoutKind::Component)
            .unwrap();
        assert_eq!(u1_body.purpose, ObstaclePurpose::Stackable);
        let u1_port = union_lp
            .keepouts
            .iter()
            .find(|k| k.kind == LiveKeepoutKind::PortCorridor)
            .unwrap();
        assert_eq!(u1_port.purpose, ObstaclePurpose::Protected);
        assert!(
            !union_ok.generation_blocked,
            "clear under stackable body away from access corridor: {:?}",
            union_ok.diagnostics
        );
        // Move cable exit onto the protected access corridor -> blocked!
        let mut blocked_cell = cell.clone();
        blocked_cell.cable_exit = Vec2 { x: 68.0, y: 35.0 };
        let live_fit_blocked = union_ok.live_placement.as_ref().unwrap();
        let snap_fit = solve_battery_fit(
            &BatteryFitContext {
                config: union_doc.mechanical.as_ref().unwrap(),
                nominal_floor_z: live_fit_blocked
                    .battery_fit
                    .as_ref()
                    .unwrap()
                    .nominal_floor_z,
                occupied_floor_z: live_fit_blocked
                    .battery_fit
                    .as_ref()
                    .unwrap()
                    .occupied_floor_z,
                min_pocket_floor_mm: live_fit_blocked
                    .battery_fit
                    .as_ref()
                    .unwrap()
                    .min_pocket_floor_mm,
                board_contours: &live_fit_blocked.effective_board_contours,
                frame_bounds: None,
                base_board_contours: None,
                outer_contours: &live_fit_blocked.outer_shell_contours,
                mounts: &[],
                closure_mounts: &[],
                gasket_mode: false,
                occupied_bands: &live_fit_blocked
                    .battery_fit
                    .as_ref()
                    .unwrap()
                    .occupied_bands,
            },
            Some(&blocked_cell),
            &KeepoutMap::from_configuration(union_doc.mechanical.as_ref().unwrap()),
        );
        // Check against full KeepoutMap reconstructed from live_keepouts:
        let mut full_map = KeepoutMap::from_configuration(union_doc.mechanical.as_ref().unwrap());
        for lk in &live_fit_blocked.keepouts {
            full_map.add_with_purpose(
                &lk.owner,
                match lk.kind {
                    LiveKeepoutKind::Component => {
                        crate::mechanical::keepouts::KeepoutKind::ComponentBody
                    }
                    LiveKeepoutKind::PortCorridor => {
                        crate::mechanical::keepouts::KeepoutKind::PortAccessCorridor
                    }
                    _ => continue,
                },
                lk.purpose,
                lk.points.clone(),
                lk.z_range,
            );
        }
        let _ = snap_fit;
        let corridor_blocked = solve_battery_fit(
            &BatteryFitContext {
                config: union_doc.mechanical.as_ref().unwrap(),
                nominal_floor_z: live_fit_blocked
                    .battery_fit
                    .as_ref()
                    .unwrap()
                    .nominal_floor_z,
                occupied_floor_z: live_fit_blocked
                    .battery_fit
                    .as_ref()
                    .unwrap()
                    .occupied_floor_z,
                min_pocket_floor_mm: live_fit_blocked
                    .battery_fit
                    .as_ref()
                    .unwrap()
                    .min_pocket_floor_mm,
                board_contours: &live_fit_blocked.effective_board_contours,
                frame_bounds: None,
                base_board_contours: None,
                outer_contours: &live_fit_blocked.outer_shell_contours,
                mounts: &[],
                closure_mounts: &[],
                gasket_mode: false,
                occupied_bands: &live_fit_blocked
                    .battery_fit
                    .as_ref()
                    .unwrap()
                    .occupied_bands,
            },
            Some(&blocked_cell),
            &full_map,
        );
        assert!(
            corridor_blocked.findings.iter().any(|f| matches!(
                f.reason,
                boardstudio_core_mechanical_base::mechanical::battery_fit::BatteryBlockReason::ObstacleIntersection(ref hit)
                    if hit.kind == crate::mechanical::keepouts::KeepoutKind::PortAccessCorridor
            )),
            "port access corridor must still block: {:?}",
            corridor_blocked.findings
        );

        // 4. courtyard_only -> Unknown(MissingGeometry); Custom -> Unknown(AmbiguousPurpose);
        //    qualified vs unqualified ModuleVolume -> Protected vs Unknown(UnverifiedAccess).
        let mut courtyard_def = definition("courtyard-only", "custom", None);
        courtyard_def.kind = PartKind::Passive;
        courtyard_def.courtyard = rectangle(-4.0, -4.0, 4.0, 4.0).points;
        let mut custom_def = make_part_def("custom-part", PartKind::Custom, -3.5, 1.9);
        custom_def.kind = PartKind::Custom;
        let mod_def = ModuleDefinition {
            id: "mod-def".into(),
            catalogue_row: None,
            name: "Module".into(),
            family: "radio".into(),
            variant: "v1".into(),
            source: boardstudio_model::hardware::HardwareSource {
                repository: "test".into(),
                revision: "1".into(),
                path: "mod".into(),
                license: "MIT".into(),
                sha256: None,
                upstream_status: None,
            },
            board: ModuleBoard {
                contours: vec![rectangle(-5.0, -5.0, 5.0, 5.0)],
                holes: vec![],
                thickness: Some(1.6),
                pcb_source: None,
                round_drills: vec![],
            },
            mounts: vec![],
            volumes: vec![
                ModuleVolume {
                    id: "qual".into(),
                    geometry: CaseOpening {
                        points: rectangle(-5.0, -5.0, 5.0, 5.0).points,
                        z: 0.0,
                        height: 2.0,
                    },
                    purpose: "radio".into(),
                    source: "datasheet".into(),
                    qualified: true,
                },
                ModuleVolume {
                    id: "unqual".into(),
                    geometry: CaseOpening {
                        points: rectangle(10.0, -5.0, 20.0, 5.0).points,
                        z: 0.0,
                        height: 2.0,
                    },
                    purpose: "radio".into(),
                    source: "estimate".into(),
                    qualified: false,
                },
            ],
            openings: vec![],
            models: vec![],
            candidate_models: vec![],
            gates: vec![],
            interfaces: vec![],
            electrical: ModuleElectrical {
                protocol: ModuleProtocol::Nonstandard,
                required_signals: vec![],
                logic_voltage: None,
                current_ma: None,
                i2c_address: None,
                pullup_ohms: None,
                driver: None,
                rotary_profile: None,
            },
            constituents: vec![],
            circuit: None,
        };
        let mut unk_doc = switch_document(
            vec![
                part_full("C1", "courtyard-only", "C1", 25.0, 35.0, 0.0, Side::Back),
                part_full("X1", "custom-part", "X1", 80.0, 35.0, 0.0, Side::Front),
            ],
            vec![courtyard_def, custom_def],
        );
        unk_doc.module_definitions.push(mod_def);
        unk_doc.modules.push(MountedModule {
            id: "M1".into(),
            definition_id: "mod-def".into(),
            host_board_id: "board".into(),
            host_instance_id: None,
            host_face: Side::Back,
            facing_face: Side::Back,
            at: Vec2 { x: 110.0, y: 35.0 },
            rotation: 0.0,
            gap: 0.0,
            attachment: ModuleAttachment::Board,
            detached: false,
            connection: None,
            service_clearance: 0.0,
            mount_supports: vec![],
        });
        unk_doc.mechanical = Some(rigid_configuration("board"));
        let unk_res = resolve(&unk_doc, &board);
        let unk_keepouts = &unk_res.live_placement.as_ref().unwrap().keepouts;
        assert_eq!(
            unk_keepouts
                .iter()
                .find(|k| k.owner == "C1")
                .unwrap()
                .purpose,
            ObstaclePurpose::Unknown(UnknownObstacleReason::MissingGeometry)
        );
        assert_eq!(
            unk_keepouts
                .iter()
                .find(|k| k.owner == "X1")
                .unwrap()
                .purpose,
            ObstaclePurpose::Unknown(UnknownObstacleReason::AmbiguousPurpose)
        );
        let mod_keepouts: Vec<_> = unk_keepouts
            .iter()
            .filter(|k| k.owner == "M1" && k.kind == LiveKeepoutKind::Module)
            .collect();
        assert!(
            mod_keepouts
                .iter()
                .any(|k| k.purpose == ObstaclePurpose::Protected),
            "qualified module volume stays Protected: {mod_keepouts:?}"
        );
        assert!(
            mod_keepouts
                .iter()
                .any(|k| k.purpose
                    == ObstaclePurpose::Unknown(UnknownObstacleReason::UnverifiedAccess)),
            "unqualified module volume becomes Unknown(UnverifiedAccess): {mod_keepouts:?}"
        );

        // 5. Gasket travel parity between solve_battery_fit and resolver::check_component_clearances_and_pcb_with_gasket.
        let mut gasket_cfg = rectangle_gasket_fixture().0.mechanical.unwrap();
        gasket_cfg.exterior_profile.typing_angle_deg = 6.0;
        let mut tall_passive = make_part_def("tall-p", PartKind::Passive, -3.5, 1.9);
        tall_passive
            .mechanical_profile
            .as_mut()
            .unwrap()
            .underside_purpose = Some(ObstaclePurpose::Stackable);
        let mut gasket_doc = switch_document(
            vec![part_full(
                "R_g",
                "tall-p",
                "R1",
                50.0,
                35.0,
                0.0,
                Side::Front,
            )],
            vec![tall_passive],
        );
        let mut gasket_cell = battery();
        gasket_cell.at = Vec2 { x: 50.0, y: 35.0 };
        gasket_cell.cable_exit = Vec2 { x: 65.0, y: 35.0 };
        gasket_cell.recess_in_wedge = true;
        gasket_cfg.battery = Some(gasket_cell);
        gasket_doc.mechanical = Some(gasket_cfg);
        let gasket_board = [rectangle(0.0, 0.0, 100.0, 70.0)];
        let gasket_res = resolve(&gasket_doc, &gasket_board);
        assert!(
            !gasket_res
                .diagnostics
                .iter()
                .any(|d| d.id == "mechanical:component-battery:R_g"),
            "gasket + tall Stackable passive must clear both solve_battery_fit and resolver: {:?}",
            gasket_res.diagnostics
        );
        // Conversely, a Protected part right at the gasket sweep boundary blocks BOTH solve_battery_fit and resolver.
        let mut prot_def = make_part_def("prot-g", PartKind::Connector, -3.5, 1.9);
        prot_def.kind = PartKind::Connector;
        let mut prot_gasket_doc = switch_document(
            vec![part_full(
                "J_g",
                "prot-g",
                "J1",
                50.0,
                35.0,
                0.0,
                Side::Front,
            )],
            vec![prot_def],
        );
        prot_gasket_doc.mechanical = gasket_doc.mechanical.clone();
        let prot_res = resolve(&prot_gasket_doc, &gasket_board);
        assert!(
            prot_res
                .diagnostics
                .iter()
                .any(|d| d.id == "mechanical:component-battery:J_g"),
            "Protected part under gasket sweep must block resolver: {:?}",
            prot_res.diagnostics
        );
        let prot_lp = prot_res.live_placement.as_ref().unwrap();
        let prot_fit_ctx = prot_lp.battery_fit.as_ref().unwrap();
        let mut prot_map =
            KeepoutMap::from_configuration(prot_gasket_doc.mechanical.as_ref().unwrap());
        for lk in &prot_lp.keepouts {
            if lk.owner == "J_g" && lk.kind == LiveKeepoutKind::Component {
                prot_map.add_with_purpose(
                    &lk.owner,
                    crate::mechanical::keepouts::KeepoutKind::ComponentBody,
                    lk.purpose,
                    lk.points.clone(),
                    lk.z_range,
                );
            }
        }
        let prot_fit = solve_battery_fit(
            &BatteryFitContext {
                config: prot_gasket_doc.mechanical.as_ref().unwrap(),
                nominal_floor_z: prot_fit_ctx.nominal_floor_z,
                occupied_floor_z: prot_fit_ctx.occupied_floor_z,
                min_pocket_floor_mm: prot_fit_ctx.min_pocket_floor_mm,
                board_contours: &prot_lp.effective_board_contours,
                frame_bounds: prot_fit_ctx.frame_bounds,
                base_board_contours: prot_fit_ctx.base_board_contours.as_deref(),
                outer_contours: &prot_lp.outer_shell_contours,
                mounts: &[],
                closure_mounts: &[],
                gasket_mode: true,
                occupied_bands: &prot_fit_ctx.occupied_bands,
            },
            prot_gasket_doc
                .mechanical
                .as_ref()
                .unwrap()
                .battery
                .as_ref(),
            &prot_map,
        );
        assert!(
            prot_fit.findings.iter().any(|f| matches!(
                f.reason,
                boardstudio_core_mechanical_base::mechanical::battery_fit::BatteryBlockReason::ObstacleIntersection(ref hit)
                    if hit.owner_id == "J_g"
            )),
            "Protected part under gasket sweep must also block solve_battery_fit: {:?}",
            prot_fit.findings
        );
    }

    #[test]
    fn compiler_emits_enclosure_max_height_error_and_blocks_accepted_ir() {
        let board = [rectangle(0.0, 0.0, 140.0, 70.0)];
        let mut cfg = rigid_configuration("board");
        let mut cell = battery();
        cell.at = Vec2 { x: 50.0, y: 35.0 };
        cell.cable_exit = Vec2 { x: 65.0, y: 35.0 };
        cfg.battery = Some(cell);
        let mut doc = switch_document(vec![], vec![]);
        doc.mechanical = Some(cfg.clone());
        let baseline = resolve(&doc, &board);
        let actual = baseline.enclosure_height_mm.expect("resolved height");

        // Exact boundary passes without error.
        let mut exact_cfg = cfg.clone();
        exact_cfg.exterior_profile.max_height_mm = Some(actual);
        doc.mechanical = Some(exact_cfg);
        let mut cache = crate::mechanical::placement::ClosureProposalCache::default();
        let (ok_assembly, ok_prepared) = resolve_accepted(&doc, &board, None, &mut cache);
        assert!(
            !ok_assembly
                .diagnostics
                .iter()
                .any(|d| d.id == "mechanical:enclosure-max-height")
        );
        assert!(ok_prepared.is_some());

        // Over limit emits mechanical:enclosure-max-height Error, blocks generation, and withholds IR.
        let mut over_cfg = cfg.clone();
        over_cfg.exterior_profile.max_height_mm = Some(actual - 0.5);
        doc.mechanical = Some(over_cfg);
        let (blocked_assembly, blocked_prepared) = resolve_accepted(&doc, &board, None, &mut cache);
        assert!(blocked_assembly.generation_blocked);
        assert!(blocked_prepared.is_none());
        let finding = blocked_assembly
            .diagnostics
            .iter()
            .find(|d| d.id == "mechanical:enclosure-max-height")
            .expect("enclosure-max-height diagnostic");
        assert_eq!(finding.severity, Severity::Error);
        assert!(finding.message.contains(&format!("{actual:.2}")));

        // Near-boundary (< 0.005 mm excess) upgrades precision to 3 decimals so rounding never hides the violation.
        let mut near_cfg = cfg;
        near_cfg.exterior_profile.max_height_mm = Some(actual - 0.002);
        doc.mechanical = Some(near_cfg);
        let near_assembly = resolve(&doc, &board);
        let near_finding = near_assembly
            .diagnostics
            .iter()
            .find(|d| d.id == "mechanical:enclosure-max-height")
            .expect("near-boundary enclosure-max-height diagnostic");
        assert!(
            near_finding.message.contains(&format!("{actual:.3}")),
            "expected 3-decimal precision for 0.002 mm excess: {}",
            near_finding.message
        );
    }

    #[test]
    fn phase_2a_lowering_never_bypasses_protected_underside_and_compiler_blocks_unknown_or_corridor()
     {
        use boardstudio_core_mechanical_base::mechanical::keepouts::KeepoutMap;

        let board = [rectangle(0.0, 0.0, 140.0, 70.0)];
        let make_part_def = |id: &str, kind: PartKind, z: f64, height: f64| {
            let mut def = definition(id, "custom", None);
            def.kind = kind;
            def.courtyard = rectangle(-3.0, -3.0, 3.0, 3.0).points;
            def.mechanical_profile = Some(MechanicalPartProfile {
                clearance_volumes: Some(vec![CaseOpening {
                    points: rectangle(-3.0, -3.0, 3.0, 3.0).points,
                    z,
                    height,
                }]),
                ..crate::test_support::profile(id)
            });
            def
        };

        // Neighboring hotswap switch SW9 forces the battery to lower (-3.6 - 0.3 = -3.9 ceiling).
        let sw_def = definition(
            "mx-hs",
            "switch",
            Some(("ceoloide/switch_mx", serde_json::json!({"hotswap": true}))),
        );

        let mut cell = battery();
        cell.at = Vec2 { x: 50.0, y: 35.0 };
        cell.cable_exit = Vec2 { x: 65.0, y: 35.0 };

        // 1. Back-mounted button with TopInterfaceFace::Top (physical bottom!) and Front pinhole
        //    with TopInterfaceFace::Bottom, plus shallow Connector/Utility: even though a lowered
        //    cell under SW9 passes strictly below z = -2.0, lowering MUST NOT bypass them.
        let mut back_btn = make_part_def("back-btn", PartKind::Passive, -2.0, 0.4);
        back_btn.top_interfaces.push(TopInterface {
            id: "boot".into(),
            label: "Boot".into(),
            face: TopInterfaceFace::Top,
            body: rectangle(-1.5, -1.5, 1.5, 1.5).points,
            aperture: None,
            z_bottom: 0.0,
            height: 0.4,
            max_proud_mm: 0.0,
            recess: None,
        });
        let mut front_pinhole = make_part_def("front-pin", PartKind::Passive, -2.0, 0.4);
        front_pinhole.top_interfaces.push(TopInterface {
            id: "rst".into(),
            label: "Reset".into(),
            face: TopInterfaceFace::Bottom,
            body: rectangle(-1.5, -1.5, 1.5, 1.5).points,
            aperture: None,
            z_bottom: 0.0,
            height: 0.4,
            max_proud_mm: 0.0,
            recess: None,
        });
        let shallow_conn = make_part_def("shallow-conn", PartKind::Connector, -2.0, 0.4);

        for (part, def) in [
            (
                part_full("BTN1", "back-btn", "B1", 50.0, 35.0, 0.0, Side::Back),
                back_btn,
            ),
            (
                part_full("RST1", "front-pin", "R1", 50.0, 35.0, 0.0, Side::Front),
                front_pinhole,
            ),
            (
                part_full("J2", "shallow-conn", "J2", 50.0, 35.0, 0.0, Side::Front),
                shallow_conn,
            ),
        ] {
            let pid = part.id.clone();
            let sw = part_full("SW9", "mx-hs", "SW9", 48.0, 35.0, 0.0, Side::Front);
            let mut doc = switch_document(vec![sw, part], vec![sw_def.clone(), def]);
            let mut cfg = rigid_configuration("board");
            cfg.battery = Some(cell.clone());
            doc.mechanical = Some(cfg.clone());
            let mut cache = crate::mechanical::placement::ClosureProposalCache::default();
            let (asm, prepared) = resolve_accepted(&doc, &board, None, &mut cache);
            assert!(
                asm.generation_blocked && prepared.is_none(),
                "lowering under SW9 must still block shallow protected {pid}: {:?}",
                asm.diagnostics
            );
            assert!(
                asm.diagnostics
                    .iter()
                    .any(|d| d.id == format!("mechanical:component-battery:{pid}")
                        || d.id == format!("mechanical:battery-access-corridor:{pid}")),
                "compiler must blame protected {pid}: {:?}",
                asm.diagnostics
            );

            // Confirm solve_battery_fit on live snapshot agrees with compiler.
            let lp = asm.live_placement.as_ref().unwrap();
            let bctx = lp.battery_fit.as_ref().unwrap();
            let mut map = KeepoutMap::from_configuration(&cfg);
            for lk in &lp.keepouts {
                map.add_with_purpose(
                    &lk.owner,
                    match lk.kind {
                        LiveKeepoutKind::HotswapSocket => KeepoutKind::HotswapSocket,
                        LiveKeepoutKind::Component => KeepoutKind::ComponentBody,
                        LiveKeepoutKind::PortCorridor => KeepoutKind::PortAccessCorridor,
                        LiveKeepoutKind::Module => KeepoutKind::ModuleVolume,
                        _ => continue,
                    },
                    lk.purpose,
                    lk.points.clone(),
                    lk.z_range,
                );
            }
            let fit = solve_battery_fit(
                &BatteryFitContext {
                    config: &cfg,
                    nominal_floor_z: bctx.nominal_floor_z,
                    occupied_floor_z: bctx.occupied_floor_z,
                    min_pocket_floor_mm: bctx.min_pocket_floor_mm,
                    board_contours: &lp.effective_board_contours,
                    frame_bounds: bctx.frame_bounds,
                    base_board_contours: bctx.base_board_contours.as_deref(),
                    outer_contours: &lp.outer_shell_contours,
                    mounts: &[],
                    closure_mounts: &[],
                    gasket_mode: false,
                    occupied_bands: &bctx.occupied_bands,
                },
                Some(&cell),
                &map,
            );
            assert!(
                fit.findings.iter().any(|f| matches!(
                    &f.reason,
                    BatteryBlockReason::ObstacleIntersection(hit) if hit.owner_id == pid
                )),
                "solve_battery_fit must also block shallow protected {pid}: {:?}",
                fit.findings
            );
        }

        // 2. Contrast: Front-mounted USB-C PortAccessCorridor above z = 0 does NOT block lowered battery,
        //    whereas underside profile.openings PortAccessCorridor DOES block resolve() + solve_battery_fit().
        let mut front_port_def = make_part_def("front-usb", PartKind::Connector, 0.2, 3.0);
        front_port_def.mechanical_profile.as_mut().unwrap().openings = Some(vec![CaseOpening {
            points: rectangle(-2.0, -2.0, 2.0, 2.0).points,
            z: 0.2,
            height: 3.0,
        }]);
        let front_part = part_full("J_TOP", "front-usb", "J_TOP", 50.0, 35.0, 0.0, Side::Front);
        let mut top_port_doc = switch_document(vec![front_part], vec![front_port_def]);
        let mut top_cfg = rigid_configuration("board");
        top_cfg.battery = Some(cell.clone());
        top_port_doc.mechanical = Some(top_cfg);
        let top_res = resolve(&top_port_doc, &board);
        assert!(
            !top_res
                .diagnostics
                .iter()
                .any(|d| d.id.starts_with("mechanical:battery-access-corridor")),
            "front-side PortAccessCorridor above z=0 must not block under-PCB battery: {:?}",
            top_res.diagnostics
        );

        let mut back_port_def = make_part_def("back-port", PartKind::Passive, -2.0, 0.4);
        back_port_def
            .mechanical_profile
            .as_mut()
            .unwrap()
            .underside_purpose = Some(ObstaclePurpose::Stackable);
        back_port_def.mechanical_profile.as_mut().unwrap().openings = Some(vec![CaseOpening {
            points: rectangle(-2.0, -2.0, 2.0, 2.0).points,
            z: -3.0,
            height: 1.4,
        }]);
        let sw_side = part_full("SW_N", "mx-hs", "SW_N", 46.0, 35.0, 0.0, Side::Front);
        let back_port = part_full("J_BOT", "back-port", "J_BOT", 50.0, 35.0, 0.0, Side::Front);
        let mut bot_port_doc = switch_document(
            vec![sw_side, back_port],
            vec![sw_def.clone(), back_port_def],
        );
        bot_port_doc.mechanical = top_port_doc.mechanical.clone();
        let bot_res = resolve(&bot_port_doc, &board);
        assert!(
            bot_res.generation_blocked
                && bot_res
                    .diagnostics
                    .iter()
                    .any(|d| d.id.starts_with("mechanical:battery-access-corridor:")),
            "underside PortAccessCorridor must block resolve(): {:?}",
            bot_res.diagnostics
        );

        // 3. UnknownObstacle (MissingGeometry & AmbiguousPurpose) blocks resolve() when overlapped,
        //    and moving the battery clear succeeds cleanly.
        let mut courtyard_only = definition("cy-only", "custom", None);
        courtyard_only.kind = PartKind::Passive;
        courtyard_only.courtyard = rectangle(-4.0, -4.0, 4.0, 4.0).points;
        let cy_part = part_full("C_UNK", "cy-only", "C_UNK", 50.0, 35.0, 0.0, Side::Back);
        let mut cy_doc = switch_document(vec![cy_part], vec![courtyard_only]);
        let mut cy_cfg = rigid_configuration("board");
        cy_cfg.battery = Some(cell.clone());
        cy_doc.mechanical = Some(cy_cfg);
        let cy_blocked = resolve(&cy_doc, &board);
        assert!(
            cy_blocked.generation_blocked
                && cy_blocked
                    .diagnostics
                    .iter()
                    .any(|d| d.id == "mechanical:battery-unknown-obstacle:C_UNK"),
            "courtyard_only overlap must block resolve(): {:?}",
            cy_blocked.diagnostics
        );
        let mut moved_cell = cell;
        moved_cell.at = Vec2 { x: 105.0, y: 35.0 };
        moved_cell.cable_exit = Vec2 { x: 120.0, y: 35.0 };
        cy_doc.mechanical.as_mut().unwrap().battery = Some(moved_cell);
        let cy_clear = resolve(&cy_doc, &board);
        assert!(
            !cy_clear.generation_blocked,
            "moving off Unknown obstacle succeeds: {:?}",
            cy_clear.diagnostics
        );

        // 4. Backward-compatible old v10 JSON document read omitting maxHeightMm / undersidePurpose / purpose.
        let mut legacy_json = serde_json::to_value(ProjectDoc::empty("legacy", "Legacy")).unwrap();
        legacy_json["mechanical"] = serde_json::json!({
            "boardId": "board",
            "method": "printed",
            "architecture": { "kind": "rigid" },
            "plateThickness": 1.5,
            "plateFoamThickness": 0.5,
            "pcbThickness": 1.6,
            "bottomFoamThickness": 0.4,
            "bottomThickness": 3.0,
            "plateToPcb": 3.5,
            "wallThickness": 2.0,
            "clearance": 0.3,
            "profiles": [{
                "definitionId": "legacy-part",
                "source": "legacy",
                "cutouts": [],
                "plateToPcb": 3.5
            }]
        });
        let legacy_doc: ProjectDoc = serde_json::from_value(legacy_json)
            .expect("legacy v10 doc deserializes without new fields");
        let legacy_mech = legacy_doc.mechanical.unwrap();
        assert!(legacy_mech.exterior_profile.max_height_mm.is_none());
        assert!(legacy_mech.profiles[0].underside_purpose.is_none());
        let legacy_keepout: LiveKeepout = serde_json::from_value(serde_json::json!({
            "owner": "P1",
            "kind": "component",
            "points": [{"x": 0.0, "y": 0.0}, {"x": 2.0, "y": 0.0}, {"x": 2.0, "y": 2.0}],
            "bounds": [{"x": 0.0, "y": 0.0}, {"x": 2.0, "y": 2.0}],
            "zRange": [-3.0, -1.6]
        }))
        .expect("legacy LiveKeepout deserializes without purpose");
        assert_eq!(legacy_keepout.purpose, ObstaclePurpose::Protected);
    }

    #[test]
    fn phase_2_review_findings_1_to_5_multi_hit_port_straddling_canonical_and_6dec_precision() {
        use boardstudio_core_mechanical_base::mechanical::keepouts::KeepoutMap;

        let board = [rectangle(0.0, 0.0, 140.0, 70.0)];
        let mut cell = battery();
        cell.at = Vec2 { x: 50.0, y: 35.0 };
        cell.cable_exit = Vec2 { x: 65.0, y: 35.0 };

        // Finding 1: Battery overlapping BOTH a Stabilizer AND a ComponentBody AND an ExistingHardware Utility
        // enforces every protected kind without one masking the others.
        let mut stab_def = definition("stab-2u", "custom", None);
        stab_def.kind = PartKind::Passive;
        stab_def.kicad_source = Some(KicadSource {
            format_version: 2,
            source: "(footprint \"STAB_MX_2u\")".into(),
        });
        stab_def.courtyard = rectangle(-4.0, -4.0, 4.0, 4.0).points;
        let mut util_def = definition("standoff-util", "custom", None);
        util_def.kind = PartKind::Utility;
        util_def.courtyard = rectangle(-3.0, -3.0, 3.0, 3.0).points;
        let mut prot_def = definition("prot-ic", "custom", None);
        prot_def.kind = PartKind::Encoder;
        prot_def.courtyard = rectangle(-3.0, -3.0, 3.0, 3.0).points;
        prot_def.mechanical_profile = Some(MechanicalPartProfile {
            clearance_volumes: Some(vec![CaseOpening {
                points: rectangle(-3.0, -3.0, 3.0, 3.0).points,
                z: -2.5,
                height: 0.9,
            }]),
            ..crate::test_support::profile("prot-ic")
        });
        let multi_doc = {
            let mut d = switch_document(
                vec![
                    part_full("STAB1", "stab-2u", "STAB1", 45.0, 35.0, 0.0, Side::Front),
                    part_full(
                        "UTIL1",
                        "standoff-util",
                        "UTIL1",
                        50.0,
                        35.0,
                        0.0,
                        Side::Front,
                    ),
                    part_full("ENC1", "prot-ic", "ENC1", 55.0, 35.0, 0.0, Side::Back),
                ],
                vec![stab_def, util_def, prot_def],
            );
            let mut cfg = rigid_configuration("board");
            cfg.battery = Some(cell.clone());
            d.mechanical = Some(cfg);
            d
        };
        let mut cache = crate::mechanical::placement::ClosureProposalCache::default();
        let (multi_asm, multi_ir) = resolve_accepted(&multi_doc, &board, None, &mut cache);
        assert!(multi_asm.generation_blocked && multi_ir.is_none());
        assert!(
            multi_asm
                .diagnostics
                .iter()
                .any(|d| d.id == "mechanical:battery-stabilizer:STAB1"),
            "missing stabilizer diagnostic: {:?}",
            multi_asm.diagnostics
        );
        assert!(
            multi_asm
                .diagnostics
                .iter()
                .any(|d| d.id == "mechanical:battery-hardware:UTIL1"),
            "missing utility ExistingHardware diagnostic: {:?}",
            multi_asm.diagnostics
        );
        assert!(
            multi_asm
                .diagnostics
                .iter()
                .any(|d| d.id == "mechanical:component-battery:ENC1"),
            "missing component diagnostic: {:?}",
            multi_asm.diagnostics
        );

        // Finding 2: Saved battery crossing an automatic USB-C connector port path must NOT
        // suppress the port corridor; BOTH PortAccessCorridor and battery-access-corridor error remain.
        let mut usb_def = definition("usb-c", "connector", None);
        usb_def.kind = PartKind::Connector;
        usb_def.port_interfaces = vec![PortInterface {
            id: "usb-c".into(),
            label: "USB-C".into(),
            at: Vec2 { x: 0.0, y: 0.0 },
            out: Vec2 { x: 0.0, y: 1.0 },
            width: 9.0,
            z_bottom: 0.0,
            height: 4.5,
            corner_radius: 1.0,
            max_reach: None,
            cable_access: None,
        }];
        let mut usb_cell = battery();
        usb_cell.at = Vec2 { x: 70.0, y: 54.0 };
        usb_cell.cable_exit = Vec2 { x: 70.0, y: 63.0 };
        let mut usb_doc = switch_document(
            vec![part_full(
                "J_USB",
                "usb-c",
                "J_USB",
                70.0,
                62.0,
                0.0,
                Side::Back,
            )],
            vec![usb_def],
        );
        let mut usb_cfg = rigid_configuration("board");
        usb_cfg.battery = Some(usb_cell);
        usb_doc.mechanical = Some(usb_cfg);
        let usb_res = resolve(&usb_doc, &board);
        assert!(
            usb_res.generation_blocked
                && usb_res
                    .diagnostics
                    .iter()
                    .any(|d| d.id == "mechanical:battery-access-corridor:J_USB"),
            "saved battery must not suppress automatic port corridor: {:?}",
            usb_res.diagnostics
        );
        assert!(
            usb_res
                .live_placement
                .as_ref()
                .unwrap()
                .keepouts
                .iter()
                .any(|k| k.owner == "J_USB" && k.kind == LiveKeepoutKind::PortCorridor),
            "PortCorridor keepout must remain published in live_placement"
        );

        // Finding 3: Straddling PortAccessCorridor (-3.0..+1.0 mm, crossing Z = 0) cannot be
        // bypassed when a neighboring SW9 lowers the battery ceiling to -3.9 mm.
        let sw_def = definition(
            "mx-hs",
            "switch",
            Some(("ceoloide/switch_mx", serde_json::json!({"hotswap": true}))),
        );
        let mut straddle_def = definition("straddle-part", "custom", None);
        straddle_def.kind = PartKind::Passive;
        straddle_def.courtyard = rectangle(-3.0, -3.0, 3.0, 3.0).points;
        straddle_def.mechanical_profile = Some(MechanicalPartProfile {
            underside_purpose: Some(ObstaclePurpose::Stackable),
            clearance_volumes: Some(vec![CaseOpening {
                points: rectangle(-3.0, -3.0, 3.0, 3.0).points,
                z: -2.0,
                height: 0.4,
            }]),
            openings: Some(vec![CaseOpening {
                points: rectangle(-2.0, -2.0, 2.0, 2.0).points,
                z: -3.0,
                height: 4.0,
            }]),
            ..crate::test_support::profile("straddle-part")
        });
        let sw_n = part_full("SW9", "mx-hs", "SW9", 46.0, 35.0, 0.0, Side::Front);
        let straddle_part = part_full(
            "STRAD",
            "straddle-part",
            "STRAD",
            50.0,
            35.0,
            0.0,
            Side::Front,
        );
        let mut straddle_doc =
            switch_document(vec![sw_n, straddle_part], vec![sw_def, straddle_def]);
        let mut straddle_cfg = rigid_configuration("board");
        straddle_cfg.battery = Some(cell.clone());
        straddle_doc.mechanical = Some(straddle_cfg.clone());
        let straddle_res = resolve(&straddle_doc, &board);
        assert!(
            straddle_res.generation_blocked
                && straddle_res
                    .diagnostics
                    .iter()
                    .any(|d| d.id.starts_with("mechanical:battery-access-corridor:")),
            "straddling (-3..+1) PortAccessCorridor must block lowered battery: {:?}",
            straddle_res.diagnostics
        );
        let straddle_lp = straddle_res.live_placement.as_ref().unwrap();
        let mut straddle_map = KeepoutMap::from_configuration(&straddle_cfg);
        for lk in &straddle_lp.keepouts {
            straddle_map.add_with_purpose(
                &lk.owner,
                match lk.kind {
                    LiveKeepoutKind::HotswapSocket => KeepoutKind::HotswapSocket,
                    LiveKeepoutKind::Component => KeepoutKind::ComponentBody,
                    LiveKeepoutKind::PortCorridor => KeepoutKind::PortAccessCorridor,
                    _ => continue,
                },
                lk.purpose,
                lk.points.clone(),
                lk.z_range,
            );
        }
        let sctx = straddle_lp.battery_fit.as_ref().unwrap();
        let straddle_fit = solve_battery_fit(
            &BatteryFitContext {
                config: &straddle_cfg,
                nominal_floor_z: sctx.nominal_floor_z,
                occupied_floor_z: sctx.occupied_floor_z,
                min_pocket_floor_mm: sctx.min_pocket_floor_mm,
                board_contours: &straddle_lp.effective_board_contours,
                frame_bounds: sctx.frame_bounds,
                base_board_contours: sctx.base_board_contours.as_deref(),
                outer_contours: &straddle_lp.outer_shell_contours,
                mounts: &[],
                closure_mounts: &[],
                gasket_mode: false,
                occupied_bands: &sctx.occupied_bands,
            },
            Some(&cell),
            &straddle_map,
        );
        assert!(
            straddle_fit.findings.iter().any(|f| matches!(
                f.reason,
                BatteryBlockReason::ObstacleIntersection(ref hit)
                    if hit.kind == KeepoutKind::PortAccessCorridor
            )),
            "solve_battery_fit must also catch straddling (-3..+1) PortAccessCorridor: {:?}",
            straddle_fit.findings
        );

        // Finding 4: Automatic placement uses canonical height inputs (including deep module_floor)
        // under tight max_height_mm so resolve() admits a placement that stays within the actual cap
        // and rejects impossible tighter caps consistently.
        let mod_def = ModuleDefinition {
            id: "deep-mod".into(),
            catalogue_row: None,
            name: "Module".into(),
            family: "radio".into(),
            variant: "v1".into(),
            source: boardstudio_model::hardware::HardwareSource {
                repository: "test".into(),
                revision: "1".into(),
                path: "mod".into(),
                license: "MIT".into(),
                sha256: None,
                upstream_status: None,
            },
            board: ModuleBoard {
                contours: vec![rectangle(-5.0, -5.0, 5.0, 5.0)],
                holes: vec![],
                thickness: Some(1.6),
                pcb_source: None,
                round_drills: vec![],
            },
            mounts: vec![MechanicalPcbHole {
                source_id: "ms1".into(),
                at: Vec2 { x: 0.0, y: 0.0 },
                diameter: 2.0,
            }],
            volumes: vec![ModuleVolume {
                id: "v1".into(),
                geometry: CaseOpening {
                    points: rectangle(-5.0, -5.0, 5.0, 5.0).points,
                    z: 0.0,
                    height: 2.0,
                },
                purpose: "radio".into(),
                source: "datasheet".into(),
                qualified: true,
            }],
            openings: vec![],
            models: vec![],
            candidate_models: vec![],
            gates: vec![],
            interfaces: vec![],
            electrical: ModuleElectrical {
                protocol: ModuleProtocol::Nonstandard,
                required_signals: vec![],
                logic_voltage: None,
                current_ma: None,
                i2c_address: None,
                pullup_ohms: None,
                driver: None,
                rotary_profile: None,
            },
            constituents: vec![],
            circuit: None,
        };
        let mut wireless_doc = switch_document(vec![], vec![]);
        wireless_doc.hardware = Some(boardstudio_model::model::HardwareConfiguration {
            transport: boardstudio_model::model::HardwareTransport::Wireless,
            ..Default::default()
        });
        wireless_doc.module_definitions.push(mod_def);
        wireless_doc.modules.push(MountedModule {
            id: "M_SUP".into(),
            definition_id: "deep-mod".into(),
            host_board_id: "board".into(),
            host_instance_id: None,
            host_face: Side::Back,
            facing_face: Side::Front,
            at: Vec2 { x: 15.0, y: 15.0 },
            rotation: 0.0,
            gap: 0.0,
            attachment: ModuleAttachment::Case,
            detached: false,
            connection: None,
            service_clearance: 0.0,
            mount_supports: vec![ModuleSupport {
                mount_id: "ms1".into(),
                hole_diameter: 2.0,
                outer_diameter: 4.0,
                z: -9.0,
                height: 8.2,
            }],
        });
        let mut wireless_cfg = rigid_configuration("board");
        wireless_cfg.battery = None;
        wireless_doc.mechanical = Some(wireless_cfg.clone());
        let baseline_wireless = resolve(&wireless_doc, &board);
        let deep_h = baseline_wireless
            .enclosure_height_mm
            .expect("baseline wireless assembly reports height");
        assert!(
            baseline_wireless.battery.is_some() && deep_h > 16.0,
            "baseline wireless doc should admit automatic battery with deep module height {deep_h}"
        );

        wireless_cfg.exterior_profile.max_height_mm = Some(deep_h + 0.1);
        wireless_doc.mechanical = Some(wireless_cfg.clone());
        let roomy_res = resolve(&wireless_doc, &board);
        assert!(
            roomy_res.battery.is_some(),
            "cap above baseline deep_h ({deep_h}) must admit automatic battery"
        );
        assert!(
            boardstudio_core_mechanical_base::mechanical::outline_prep::preview_automatic_battery(
                &wireless_doc,
                &wireless_cfg,
                &board,
                None,
            )
            .is_some(),
            "preview_automatic_battery must match resolve when cap >= deep_h"
        );

        wireless_cfg.exterior_profile.max_height_mm = Some(deep_h - 0.2);
        wireless_doc.mechanical = Some(wireless_cfg.clone());
        let tight_res = resolve(&wireless_doc, &board);
        assert!(
            tight_res.battery.is_none(),
            "canonical height inputs must realize module_floor makes height {deep_h} > {:.1} and omit cell",
            deep_h - 0.2
        );
        assert!(
            boardstudio_core_mechanical_base::mechanical::outline_prep::preview_automatic_battery(
                &wireless_doc,
                &wireless_cfg,
                &board,
                None,
            )
            .is_none(),
            "preview_automatic_battery must agree with resolve and omit cell when cap < deep_h"
        );

        // Finding 5: 6-decimal near-boundary violation (18.000002 vs 18.000000) shows distinct strings.
        let mut micro_doc = switch_document(vec![], vec![]);
        let mut micro_cfg = rigid_configuration("board");
        micro_cfg.battery = Some(cell);
        micro_doc.mechanical = Some(micro_cfg.clone());
        let micro_base = resolve(&micro_doc, &board).enclosure_height_mm.unwrap();
        micro_cfg.exterior_profile.max_height_mm = Some(micro_base - 0.000002);
        micro_doc.mechanical = Some(micro_cfg);
        let micro_res = resolve(&micro_doc, &board);
        let micro_diag = micro_res
            .diagnostics
            .iter()
            .find(|d| d.id == "mechanical:enclosure-max-height")
            .expect("0.000002 mm excess emits diagnostic");
        assert!(
            micro_diag.message.contains(&format!("{micro_base:.6}"))
                && micro_diag
                    .message
                    .contains(&format!("{:.6}", micro_base - 0.000002)),
            "expected 6-decimal distinct values: {}",
            micro_diag.message
        );
    }

    #[test]
    fn phase_2_review_recheck2_battery_owner_collision_and_tilted_bezel_preview_parity() {
        // 1. Authored opening literally named "battery" still blocks the battery with
        //    non-duplicated diagnostic targets.
        let board = [rectangle(0.0, 0.0, 140.0, 70.0)];
        let mut cell = battery();
        cell.at = Vec2 { x: 50.0, y: 35.0 };
        cell.cable_exit = Vec2 { x: 65.0, y: 35.0 };
        let opening = MechanicalOpening {
            id: "battery".into(),
            vertices: rectangle(45.0, 30.0, 55.0, 40.0)
                .points
                .into_iter()
                .enumerate()
                .map(|(i, point)| MechanicalOpeningVertex {
                    id: format!("v{i}"),
                    point,
                })
                .collect(),
            z: -4.0,
            height: 2.5,
            next_vertex_identity: 4,
        };
        let mut opening_cfg = rigid_configuration("board");
        opening_cfg.battery = Some(cell.clone());
        opening_cfg.openings = Some(vec![opening]);
        let mut opening_doc = switch_document(vec![], vec![]);
        opening_doc.mechanical = Some(opening_cfg);
        let opening_res = resolve(&opening_doc, &board);
        assert!(opening_res.generation_blocked);
        let port_diag = opening_res
            .diagnostics
            .iter()
            .find(|d| d.id == "mechanical:battery-access-corridor:battery")
            .expect("battery-named opening must emit corridor conflict");
        assert_eq!(port_diag.target_ids, vec!["battery".to_owned()]);

        // Courtyard-only component literally named "battery" also emits unique target ["battery"].
        let mut bat_part_def = definition("bat-part", "custom", None);
        bat_part_def.courtyard = rectangle(-4.0, -4.0, 4.0, 4.0).points;
        let mut bat_part_cfg = rigid_configuration("board");
        bat_part_cfg.battery = Some(cell);
        let mut bat_part_doc = switch_document(
            vec![part_full(
                "battery",
                "bat-part",
                "battery",
                50.0,
                35.0,
                0.0,
                Side::Back,
            )],
            vec![bat_part_def],
        );
        bat_part_doc.mechanical = Some(bat_part_cfg);
        let bat_part_res = resolve(&bat_part_doc, &board);
        let unknown_diag = bat_part_res
            .diagnostics
            .iter()
            .find(|d| d.id == "mechanical:battery-unknown-obstacle:battery")
            .expect("battery-named courtyard part must emit unknown-obstacle diagnostic");
        assert_eq!(unknown_diag.target_ids, vec!["battery".to_owned()]);

        // 2. Tilted wireless Rigid case with snug switches triggers automatic bezel
        //    expansion; preview_automatic_battery must share the expanded bezel with resolve().
        let snug_board = [rectangle(0.0, 0.0, 76.2, 38.1)];
        let sw_def = definition("sw", "switch", None);
        let switches: Vec<_> = [9.525, 28.575, 47.625, 66.675]
            .into_iter()
            .enumerate()
            .flat_map(|(col, x)| {
                [9.525, 28.575]
                    .into_iter()
                    .enumerate()
                    .map(move |(row, y)| part_at(&format!("sw_{col}_{row}"), "sw", x, y))
            })
            .collect();
        let mut tilt_doc = switch_document(switches, vec![sw_def]);
        tilt_doc.hardware = Some(boardstudio_model::model::HardwareConfiguration {
            transport: boardstudio_model::model::HardwareTransport::Wireless,
            ..Default::default()
        });
        let mut tilt_cfg = rigid_configuration("board");
        tilt_cfg.closure_mounts = None;
        tilt_cfg.battery = None;
        tilt_cfg.exterior_profile.typing_angle_deg = 7.0;
        tilt_doc.mechanical = Some(tilt_cfg.clone());
        let expanded_res = resolve(&tilt_doc, &snug_board);
        assert!(
            expanded_res.battery.is_some(),
            "snug tilted wireless assembly must fit an automatic battery"
        );
        let expanded_h = expanded_res
            .enclosure_height_mm
            .expect("expanded assembly height");

        let min_auto_cap =
            |base_doc: &ProjectDoc, base_cfg: &MechanicalConfiguration, upper: f64| -> (f64, f64) {
                let mut lo = 10.0;
                let mut hi = upper;
                for _ in 0..10 {
                    let mid = 0.5 * (lo + hi);
                    let mut trial_cfg = base_cfg.clone();
                    trial_cfg.exterior_profile.max_height_mm = Some(mid);
                    let mut trial_doc = base_doc.clone();
                    trial_doc.mechanical = Some(trial_cfg);
                    if resolve(&trial_doc, &snug_board).battery.is_some() {
                        hi = mid;
                    } else {
                        lo = mid;
                    }
                }
                (lo, hi)
            };

        let (exp_lo, exp_hi) = min_auto_cap(&tilt_doc, &tilt_cfg, expanded_h);

        // Disabling automatic bezel probe (`closure_mounts: Some(vec![])`) shows the
        // unexpanded frame admits automatic batteries at strictly lower max_height_mm caps.
        let mut thin_cfg = tilt_cfg.clone();
        thin_cfg.closure_mounts = Some(Vec::new());
        let mut thin_doc = tilt_doc.clone();
        thin_doc.mechanical = Some(thin_cfg.clone());
        let (unexp_lo, unexp_hi) = min_auto_cap(&thin_doc, &thin_cfg, expanded_h);
        assert!(
            exp_lo > unexp_hi + 0.3,
            "expected bezel expansion under 7° tilt to raise minimum auto cap ({exp_lo}..{exp_hi}) above unexpanded ({unexp_lo}..{unexp_hi})"
        );

        let mid_cap = 0.5 * (unexp_hi + exp_lo);
        thin_cfg.exterior_profile.max_height_mm = Some(mid_cap);
        thin_doc.mechanical = Some(thin_cfg.clone());
        assert!(
            resolve(&thin_doc, &snug_board).battery.is_some(),
            "unexpanded frame must admit automatic battery at mid_cap {mid_cap}"
        );
        assert!(
            boardstudio_core_mechanical_base::mechanical::outline_prep::preview_automatic_battery(
                &thin_doc,
                &thin_cfg,
                &snug_board,
                None,
            )
            .is_some(),
            "unexpanded preview_automatic_battery must admit automatic battery at {mid_cap}"
        );

        tilt_cfg.exterior_profile.max_height_mm = Some(mid_cap);
        tilt_doc.mechanical = Some(tilt_cfg.clone());
        assert!(
            resolve(&tilt_doc, &snug_board).battery.is_none(),
            "resolve must omit cell when cap {mid_cap} is below expanded minimum {exp_lo}"
        );
        assert!(
            boardstudio_core_mechanical_base::mechanical::outline_prep::preview_automatic_battery(
                &tilt_doc,
                &tilt_cfg,
                &snug_board,
                None,
            )
            .is_none(),
            "preview_automatic_battery must share expanded bezel and also omit cell at {mid_cap}"
        );

        tilt_cfg.exterior_profile.max_height_mm = Some(exp_hi + 0.05);
        tilt_doc.mechanical = Some(tilt_cfg.clone());
        assert!(resolve(&tilt_doc, &snug_board).battery.is_some());
        assert!(
            boardstudio_core_mechanical_base::mechanical::outline_prep::preview_automatic_battery(
                &tilt_doc,
                &tilt_cfg,
                &snug_board,
                None,
            )
            .is_some()
        );
    }
}
