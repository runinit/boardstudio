//! Mechanical assembly resolution entrypoints (`resolve`, `resolve_accepted`).

use crate::geometry2d::same_ring;
use crate::model::*;

use crate::compilers;
use crate::construction;
use crate::mechanical::clearance;
use crate::mechanical::datums;
use crate::mechanical::inputs;
use crate::mechanical::joints;
use crate::mechanical::keepouts::KeepoutMap;
use crate::mechanical::outline_prep;
use crate::mechanical::outline_prep::{PlacementGeometry, gasket_board_outline};
use crate::mechanical::part_geometry::{self, BatterySpace, PartGeometry, resolve_battery_space};
use crate::mechanical::placement::ClosureProposalCache;
use crate::mechanical::ports;
use crate::mechanical::profiles::empty_assembly;
use crate::mechanical::stack::dimensions_are_valid;
use crate::mechanical::types::MechanicalResolver;
use crate::stages;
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
) -> Option<(
    datums::EnclosureDatums,
    Vec<Contour>,
    Option<SlopedUnderside>,
)> {
    let BatterySpace {
        height: battery_height,
        foam_exclusions,
    } = resolve_battery_space(resolver, contours)?;
    resolver.result.battery = resolver.config.battery.clone();
    let battery_top_z =
        resolver
            .config
            .battery
            .as_ref()
            .map_or(-resolver.config.pcb_thickness, |battery| {
                let sloped = part_geometry::sloped_plane_for_battery(resolver.config, battery);
                let envelope = part_geometry::effective_battery_keepout(
                    battery,
                    sloped.as_ref(),
                    resolver.config.clearance,
                );
                let bounds = crate::geometry2d::points_bounds(&envelope);
                keepouts.battery_ceiling_z(&envelope, bounds, resolver.config.clearance)
            });
    let occupied_floor_z = component_volumes
        .iter()
        .map(|(_, volume)| volume.z)
        .fold(-resolver.config.pcb_thickness, f64::min);
    let has_tilt = SlopedUnderside::has_underside_tilt(&resolver.config.exterior_profile);
    let (wedge_gain_mm, battery_sloped) = match resolver.config.battery.as_ref() {
        Some(battery)
            if battery.recess_in_wedge
                && has_tilt
                && SlopedUnderside::supports_wedge_recess(resolver.config) =>
        {
            let wedge_bounds_contours = if frame_contours.is_empty() {
                contours
            } else {
                frame_contours
            };
            let (lo, hi) = crate::geometry2d::contour_bounds(wedge_bounds_contours);
            match SlopedUnderside::from_tilt_angles(
                resolver.config.exterior_profile.typing_angle_deg,
                resolver.config.exterior_profile.tenting_angle_deg,
                lo,
                hi,
                0.0,
            ) {
                Some(sloped) if battery.follow_underside => (
                    sloped.sloped_battery_wedge_gain(battery, resolver.config.bottom_thickness),
                    true,
                ),
                Some(sloped) => {
                    let envelope =
                        part_geometry::battery_keepout(battery, resolver.config.clearance);
                    (
                        sloped.wedge_gain_for_polygon(&envelope, resolver.config.bottom_thickness),
                        false,
                    )
                }
                None => (0.0, false),
            }
        }
        _ => (0.0, false),
    };
    let underside_tilt = if has_tilt {
        let tilt_contours = if frame_contours.is_empty() {
            contours
        } else {
            frame_contours
        };
        let (lo, hi) = crate::geometry2d::contour_bounds(tilt_contours);
        SlopedUnderside::from_tilt_angles(
            resolver.config.exterior_profile.typing_angle_deg,
            resolver.config.exterior_profile.tenting_angle_deg,
            lo,
            hi,
            0.0,
        )
    } else {
        None
    };
    let datums = datums::EnclosureDatums::solve(datums::DatumSolveInput {
        config: resolver.config,
        nominal_floor_z: floor_z,
        occupied_floor_z,
        battery_top_z,
        battery_height,
        wedge_gain_mm,
        battery_sloped,
    });
    // A flat sheet or Sandwich bottom cannot sculpt a pocket under its floor,
    // so the requested wedge recess is reported while the floor drops to fit.
    if let Some(battery) = resolver.config.battery.as_ref()
        && battery.recess_in_wedge
        && has_tilt
        && !SlopedUnderside::supports_wedge_recess(resolver.config)
    {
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
            resolver.issue(
                "battery-wedge-recess-unsupported",
                Severity::Info,
                "The battery is recessed into the typing wedge, but this bottom cannot carry a sculpted pocket; the flat floor drops to fit the cell.",
                vec!["battery".into(), "bottom".into()],
            );
        }
    }
    if resolver.config.battery.is_some() {
        keepouts.set_battery_z_range(datums.battery_z, datums.battery_z + datums.battery_height);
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
    Some((datums, foam_exclusions, underside_tilt))
}

/// Mount-warning, component-clearance, and suspension-boss phase. Returns
/// the collected suspension bosses for the compile context.
fn check_mounts_clearances_and_bosses(
    resolver: &mut MechanicalResolver<'_>,
    seed_flags: &stages::ClosureSeedFlags,
    component_volumes: &[(String, CaseOpening)],
    pcb_reference_contours: Vec<Contour>,
    datums: &datums::EnclosureDatums,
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
    resolver.check_component_clearances_and_pcb_with_gasket(
        component_volumes,
        pcb_reference_contours,
        (
            datums.pcb_bottom,
            datums.battery_z,
            datums.battery_height,
            datums.floor_z,
            datums.battery_gasket_clearance,
        ),
    );
    resolver.collect_suspension_bosses(datums.pcb_bottom, datums.floor_z)
}

/// Compiler output carried from architecture compilation into the joint,
/// port, and finalization phases.
struct CompiledPhase {
    joints: Vec<joints::JointSpec>,
    extra_ports: Vec<ports::AutoPort>,
    all_auto_ports: Vec<ports::AutoPort>,
    outer_shell_contours: Vec<Contour>,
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
    let mut all_auto_ports = ctx.auto_openings.to_vec();
    all_auto_ports.extend(extra_ports.iter().cloned());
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
    resolver.result.gasket_supports = compiled.gasket_supports;
    resolver.result.gasket_tracks = compiled.gasket_tracks;
    resolver.result.closure_sites = compiled.closure_sites;
    resolver.result.magnetic_rails = compiled.magnetic_rails;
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
        all_auto_ports,
        outer_shell_contours: compiled.outer_shell_contours,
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
            &compiled_phase.all_auto_ports,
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

fn sanitized_nonneg(value: f64) -> f64 {
    if value.is_finite() && value >= 0.0 {
        value
    } else {
        0.0
    }
}

#[allow(clippy::too_many_arguments)]
fn populate_live_placement(
    resolver: &mut MechanicalResolver<'_>,
    effective_contours: &[Contour],
    frame_contours: &[Contour],
    keepouts: &KeepoutMap,
    datums: Option<&datums::EnclosureDatums>,
    compiled_outer: Vec<Contour>,
    gasket: Option<LiveGasketContext>,
    magnetic_shell: Option<LiveMagneticShell>,
    battery_underside_plane: Option<SlopedPlaneSpec>,
) {
    let config = resolver.config;
    let gasket_spec = crate::mechanical::gasket::shared::GasketSpec::of(&config.architecture);
    let closure_spec = gasket_spec.map(|spec| spec.closure.clone());

    let bottom_contours = resolver
        .result
        .case
        .bodies
        .iter()
        .find(|entry| entry.body.id == "bottom")
        .filter(|entry| {
            entry
                .contours
                .iter()
                .any(|contour| !contour.hole && contour.points.len() >= 3)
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
    } else if let Some(bottom) = bottom_contours {
        bottom
    } else if let Some(fallback) = fallback_outer {
        fallback
    } else if !frame_contours.is_empty() {
        frame_contours.to_vec()
    } else {
        effective_contours.to_vec()
    };
    let gasket = gasket.or(fallback_gasket);
    let magnetic_shell = magnetic_shell.or(fallback_shell);

    let stack_bottom = resolver
        .result
        .stack
        .iter()
        .map(|layer| layer.z)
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
    let tray_driver_radius = if config.architecture.is_tray() {
        let radius = crate::mechanical::types::TRAY_PLATE_DRIVER_HOLE_MM / 2.0
            + crate::mechanical::dfm::minimum_web(config);
        (radius.is_finite() && radius > 0.0).then_some(radius)
    } else {
        None
    };
    let (travel_down, travel_up, travel_tolerance) = gasket_spec.map_or((0.0, 0.0, 0.0), |spec| {
        let compression = spec.compression;
        (
            sanitized_nonneg(compression.downward_travel_mm),
            sanitized_nonneg(compression.upward_travel_mm),
            sanitized_nonneg(compression.tolerance_mm),
        )
    });
    let (minimum_wall, settings_tolerance) = gasket_spec.map_or(
        (
            GasketTuningSpec::default().minimum_wall_mm,
            GasketCompressionSpec::poron_default().tolerance_mm,
        ),
        |spec| (spec.tuning.minimum_wall_mm, spec.compression.tolerance_mm),
    );
    let settings_tolerance = sanitized_nonneg(settings_tolerance);
    let minimum_wall = sanitized_nonneg(minimum_wall) + settings_tolerance;

    let battery_underside_plane = battery_underside_plane.or_else(|| {
        if !SlopedUnderside::supports_wedge_recess(config) {
            return None;
        }
        let wedge_contours = if outer_shell_contours.is_empty() {
            effective_contours
        } else {
            &outer_shell_contours
        };
        let min_floor = crate::mechanical::dfm::bottom_rules(config)
            .map_or(1.0, |rules| rules.min_pocket_floor.0)
            .max(1.0);
        let floor_offset_mm = config.bottom_thickness.max(min_floor);
        let plane = if let Some(d) = datums {
            crate::mechanical::tilt::ResolvedUnderside::resolve(
                config,
                d,
                wedge_contours,
                d.bottom_z,
                d.floor_z,
                None,
                "bottom",
                &mut Vec::new(),
            )
            .map(|resolved| resolved.plane)
        } else {
            let (lo, hi) = crate::geometry2d::contour_bounds(wedge_contours);
            SlopedUnderside::from_tilt_angles(
                config.exterior_profile.typing_angle_deg,
                config.exterior_profile.tenting_angle_deg,
                lo,
                hi,
                keepouts.stack_range().0,
            )
        }?;
        Some(SlopedPlaneSpec {
            origin: plane.origin,
            normal: plane.normal,
            floor_offset_mm,
        })
    });

    resolver.result.live_placement = Some(LivePlacementContext {
        effective_board_contours: effective_contours.to_vec(),
        outer_shell_contours,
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
        closure_spec,
        gasket,
        magnetic_shell,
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
            let keepouts = KeepoutMap::from_configuration(resolver.config);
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
                &keepouts,
                None,
                Vec::new(),
                None,
                None,
                None,
            );
        }
        return (resolver.result, None, stage1_only());
    };
    let contours = resolved_outline.contours();
    let base_board_contours = resolved_outline.base_board_contours();
    let base_diagnostics = resolver.result.diagnostics.clone();
    let placement = resolver.prepare_placement(board, contours, &frame_contours);
    let (frame_contours, placement, floor_z) = stages::run_bezel_probe(
        &mut resolver,
        board,
        contours,
        frame_contours,
        placement,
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
        &mut keepouts,
        &mut result.diagnostics,
    );
    let mut resolver = MechanicalResolver {
        document,
        config: &effective_config,
        result,
    };
    let Some((datums, foam_exclusions, underside_tilt)) = resolve_battery_and_datums(
        &mut resolver,
        &mut keepouts,
        &component_volumes,
        floor_z,
        contours,
        &frame_contours,
    ) else {
        if run_finalize_and_live {
            populate_live_placement(
                &mut resolver,
                contours,
                &frame_contours,
                &keepouts,
                None,
                Vec::new(),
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
    let prepared = finalize_and_publish_plate(
        &mut resolver,
        contours,
        &pcb_requirements,
        &component_volumes,
        part_volume_count,
        retain_preparation,
        &now_ms,
        stage4_start,
        &mut timings,
    );
    populate_live_placement(
        &mut resolver,
        contours,
        &frame_contours,
        &keepouts,
        Some(&datums),
        compiled_phase.outer_shell_contours,
        compiled_phase.live_gasket,
        compiled_phase.live_magnetic_shell,
        battery_underside_plane,
    );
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
