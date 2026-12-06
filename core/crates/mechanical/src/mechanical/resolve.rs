//! Mechanical assembly resolution entrypoints (`resolve`, `resolve_accepted`).

use crate::geometry2d::same_ring;
use crate::model::*;

use super::clearance;
use super::compilers;
use super::construction;
use super::datums;
use super::inputs;
use super::joints;
use super::keepouts::{KeepoutKind, KeepoutMap};
use super::outline_prep;
use super::outline_prep::{PlacementGeometry, gasket_board_outline};
use super::part_geometry::{self, BatterySpace, PartGeometry, resolve_battery_space};
use super::placement::ClosureProposalCache;
use super::ports;
use super::profiles::{empty_assembly, plate_case_ir};
use super::stack::{dimensions_are_valid, frame_dimensions_are_valid, resolve_foam_contours};
use super::stages;
use super::types::{MechanicalResolver, expanded_outline};

impl<'a> MechanicalResolver<'a> {
    pub(super) fn resolve_frame_contours_with_offset(
        &mut self,
        contours: &[Contour],
        extra_offset: f64,
    ) -> Vec<Contour> {
        let mut frame_contours = contours.to_vec();
        if frame_dimensions_are_valid(self.config) {
            match expanded_outline(
                contours,
                self.config.wall_thickness + self.config.clearance + extra_offset,
                self.document.revision,
            ) {
                Ok(expanded) => {
                    frame_contours = expanded;
                    if compilers::is_monolithic_tray(self.config) {
                        // Recessed tray: the switch plate drops inside the cavity on the
                        // PCB outline, leaving `clearance` to the cavity wall. Never alias
                        // the plate to the outer shell silhouette.
                        self.result.plate_contours = contours.to_vec();
                    } else if !compilers::is_gasket_architecture(self.config) {
                        self.result.plate_contours = frame_contours.clone();
                    }
                }
                Err(message) => {
                    self.issue("frame-outline", Severity::Error, &message, vec![]);
                }
            }
        }
        frame_contours
    }

    pub(super) fn resolve_frame_contours(&mut self, contours: &[Contour]) -> Vec<Contour> {
        self.resolve_frame_contours_with_offset(contours, 0.0)
    }

    pub(super) fn validate_base_inputs(
        &mut self,
        contours: &[Contour],
        incompatible_switches: Vec<String>,
    ) -> Option<&'a Board> {
        let config = self.config;
        if !incompatible_switches.is_empty() {
            self.issue(
                "switch-family",
                Severity::Error,
                "Switches with different mounting heights cannot share one plate; split the assembly or choose compatible switch fits.",
                incompatible_switches,
            );
        }
        if self
            .document
            .mechanical
            .as_ref()
            .is_some_and(|stored| !dimensions_are_valid(stored))
            || !dimensions_are_valid(config)
        {
            self.issue(
                "dimensions",
                Severity::Error,
                "Assembly thicknesses must be positive and clearances nonnegative finite millimetres.",
                vec![],
            );
            return None;
        }
        if contours
            .iter()
            .any(|c| !crate::case::valid_opening_polygon(&c.points))
        {
            self.issue(
                "contours",
                Severity::Error,
                "Assembly contours must contain finite closed polygons.",
                vec![],
            );
            return None;
        }
        if config
            .mounts
            .iter()
            .chain(config.closure_mounts.iter().flatten())
            .any(|m| {
                !m.at.x.is_finite()
                    || !m.at.y.is_finite()
                    || !m.hole_diameter.is_finite()
                    || m.hole_diameter <= 0.0
            })
        {
            self.issue(
                "mount-geometry",
                Severity::Error,
                "Mount positions and diameters must be finite and diameters positive.",
                vec![],
            );
            return None;
        }
        if contours.is_empty() {
            self.issue(
                "outline",
                Severity::Error,
                "An assembly requires a resolved board outline.",
                vec![],
            );
        }
        if config.plate_foam_thickness > config.plate_to_pcb {
            self.issue(
                "foam-engagement",
                Severity::Error,
                "Plate foam exceeds the plate-to-PCB clearance.",
                vec!["plate-foam".into()],
            );
        }
        if config.integrated_plate_frame && config.method == PlateMethod::PcbFr4 {
            self.issue(
                "fr4-integrated-frame",
                Severity::Error,
                "A planar PCB-FR4 plate cannot encode an integrated case rim.",
                vec!["plate".into()],
            );
        }
        if config.integrated_plate_frame && config.mount == MechanicalMount::Gasket {
            self.issue(
                "gasket-rigid-frame",
                Severity::Error,
                "A gasket plate must remain mechanically separate from the rigid frame.",
                vec!["plate".into()],
            );
        }
        if config.mount == MechanicalMount::Gasket
            && !config.gasket_travel.is_some_and(|travel| {
                travel.is_finite() && travel > 0.0 && travel < config.plate_to_pcb
            })
        {
            self.issue(
                "gasket-travel",
                Severity::Error,
                "Gasket mounting requires positive travel smaller than the plate-to-PCB clearance, keeping the plate clear of the rigid rim.",
                vec!["plate".into()],
            );
        }
        if config.method == PlateMethod::PcbFr4 {
            self.issue(
                "fr4-routing",
                Severity::Warning,
                "Sharp internal rectangular corners require a reviewed routing radius; PCB process capability is not implied by a valid plate outline.",
                vec!["plate".into()],
            );
        }
        let Some(board) = self
            .document
            .boards
            .iter()
            .find(|board| board.id == config.board_id)
        else {
            self.issue(
                "board",
                Severity::Error,
                "Select an existing board for the mechanical assembly.",
                vec![],
            );
            return None;
        };
        self.validate_stabilizer_overrides(board);
        Some(board)
    }

    fn validate_stabilizer_overrides(&mut self, board: &Board) {
        let mut seen = std::collections::BTreeSet::new();
        for stabilizer in self.config.stabilizers.iter().flatten() {
            if !seen.insert(&stabilizer.part_id)
                || !board.part_ids.contains(&stabilizer.part_id)
                || !self
                    .document
                    .parts
                    .iter()
                    .any(|p| p.id == stabilizer.part_id)
                || !stabilizer.units.is_finite()
                || stabilizer.units <= 0.0
                || stabilizer.rotation.is_some_and(|v| !v.is_finite())
            {
                self.issue(
                    &format!("stabilizer-override:{}", stabilizer.part_id),
                    Severity::Error,
                    "Stabilizer overrides require a unique existing board part, positive finite units and finite rotation.",
                    vec![stabilizer.part_id.clone()],
                );
            }
        }
    }

    fn resolve_foam(
        &mut self,
        base: &[Contour],
        clearances: &[Contour],
        issue_id: &str,
        target: &str,
        thickness: f64,
    ) -> Vec<Contour> {
        if thickness == 0.0 {
            return Vec::new();
        }
        match resolve_foam_contours(base, clearances) {
            Ok(contours) => contours,
            Err(message) => {
                self.issue(issue_id, Severity::Error, &message, vec![target.into()]);
                base.to_vec()
            }
        }
    }

    pub(super) fn collect_module_and_hardware(
        &mut self,
        board: &Board,
        module_resolution: &crate::model::ModuleResolution,
        component_volumes: &mut Vec<(String, CaseOpening)>,
        profile_openings: &mut Vec<CaseOpening>,
        keepouts: &mut KeepoutMap,
    ) -> f64 {
        for finding in crate::modules::embedded_findings(self.document, &self.config.board_id)
            .iter()
            .filter(|finding| finding.scope == Scope::Case)
        {
            self.issue(
                &finding.id,
                finding.severity.clone(),
                &finding.message,
                finding.target_ids.clone(),
            );
        }
        for part in self
            .document
            .parts
            .iter()
            .filter(|part| board.part_ids.contains(&part.id))
        {
            if let Some(definition) = self
                .document
                .definitions
                .iter()
                .find(|definition| definition.id == part.definition_id)
            {
                for gate in definition
                    .hardware_profile
                    .iter()
                    .flat_map(|profile| &profile.gates)
                    .filter(|gate| gate.output == HardwareOutput::Mechanical)
                {
                    self.issue(
                        &format!("hardware/{}/{}", part.id, gate.code),
                        Severity::Error,
                        &gate.message,
                        vec![part.id.clone()],
                    );
                }
            }
        }
        let mut module_floor = f64::INFINITY;
        for finding in module_resolution
            .findings
            .iter()
            .filter(|f| f.scope == Scope::Case)
        {
            self.issue(
                &finding.id,
                finding.severity.clone(),
                &finding.message,
                finding.target_ids.clone(),
            );
        }
        for module in &module_resolution.modules {
            let Some(instance) = self.document.modules.iter().find(|m| m.id == module.id) else {
                continue;
            };
            let travel = if instance.attachment == ModuleAttachment::Board
                && self.config.mount == MechanicalMount::Gasket
            {
                self.config.gasket_travel.unwrap_or(0.0)
            } else {
                0.0
            };
            for support in &module.mount_supports {
                module_floor = module_floor.min(support.z);
                let radius = support.outer_diameter / 2.;
                keepouts.add_volume(
                    &module.id,
                    KeepoutKind::ExistingHardware,
                    &CaseOpening {
                        points: crate::geometry2d::regular_polygon(
                            support.at, radius, radius, 32, true,
                        ),
                        z: support.z,
                        height: support.height,
                    },
                    self.config,
                );
            }
            for volume in module
                .board
                .iter()
                .chain(module.volumes.iter().map(|v| &v.geometry))
            {
                let mut swept = volume.clone();
                swept.z -= travel + instance.service_clearance;
                swept.height += 2.0 * (travel + instance.service_clearance);
                module_floor = module_floor.min(swept.z);
                component_volumes.push((module.id.clone(), swept));
            }
            profile_openings.extend(module.openings.iter().map(|v| v.geometry.clone()));
            if module
                .volumes
                .iter()
                .chain(&module.openings)
                .any(|v| !v.qualified)
            {
                self.issue(
                    &format!("module/{}/unqualified-volume", module.id),
                    Severity::Error,
                    "Module occupancy or access geometry requires qualification before exact case output.",
                    vec![module.id.clone()],
                );
            }
        }
        module_floor
    }

    pub(super) fn prepare_placement(
        &mut self,
        board: &Board,
        contours: &[Contour],
        frame_contours: &[Contour],
    ) -> PlacementGeometry {
        outline_prep::build_keepouts(self, board, contours, frame_contours)
    }

    fn check_component_clearances_and_pcb(
        &mut self,
        component_volumes: &[(String, CaseOpening)],
        pcb_reference_contours: Vec<Contour>,
        (pcb_bottom, battery_z, battery_height, floor_z): (f64, f64, f64, f64),
    ) {
        let config = self.config;
        let battery_envelope = config
            .battery
            .as_ref()
            .map(|battery| part_geometry::battery_keepout(battery, config.clearance));
        let battery_top = battery_z + battery_height;
        for (part_id, volume) in component_volumes {
            if volume.z < floor_z - 1e-7 {
                self.issue(
                    &format!("component-floor:{part_id}"),
                    Severity::Error,
                    "Component clearance envelope extends below the case floor.",
                    vec![part_id.clone(), "bottom".into()],
                );
            }
            if volume.z < battery_top.min(pcb_bottom)
                && volume.z + volume.height > battery_z
                && battery_envelope
                    .as_ref()
                    .is_some_and(|envelope| crate::geometry2d::overlaps(&volume.points, envelope))
            {
                self.issue(
                    &format!("component-battery:{part_id}"),
                    Severity::Error,
                    "Component clearance envelope intersects the battery space.",
                    vec![part_id.clone(), "battery".into()],
                );
            }
        }
        self.result.pcb_reference = Some(plate_case_ir(
            self.document.revision,
            "pcb-reference",
            "PCB reference",
            &config.board_id,
            Some(pcb_bottom),
            config.pcb_thickness,
            pcb_reference_contours,
        ));
    }

    fn finalize_plate(&mut self, component_volumes: &[(String, CaseOpening)]) {
        let (plate_bottom, plate_top, target_body_id) =
            if let Some(plate) = self.result.case.bodies.iter().find(|entry| {
                entry.body.id == "plate" && entry.body.effective_role() == BodyRole::Plate
            }) {
                let mut resolved = plate.contours.clone();
                let (plate_bottom, plate_top) = datums::plate_stock_range(&plate.body);
                // Subtract through-openings clipped into the plate (e.g. Sandwich manual/profile
                // openings) so FR4 export and component interference stay in parity with CAD.
                if let Some(openings) = &plate.body.openings {
                    for opening in openings.iter().filter(|o| {
                        o.z <= plate_bottom + 1e-6 && o.z + o.height >= plate_top - 1e-6
                    }) {
                        resolved = crate::geometry2d::subtract_polygon(&resolved, &opening.points);
                    }
                }
                self.result.plate_contours = resolved;
                (plate_bottom, plate_top, "plate")
            } else if (matches!(
                self.config.architecture,
                Some(EnclosureArchitecture::IntegratedPlate { .. })
            ) || self.config.integrated_plate_frame)
                && self
                    .result
                    .case
                    .bodies
                    .iter()
                    .any(|entry| entry.body.id == "top-case")
            {
                (
                    self.config.plate_to_pcb,
                    self.config.plate_to_pcb + self.config.plate_thickness,
                    "top-case",
                )
            } else {
                return;
            };
        let mut intersecting_z = component_volumes
            .iter()
            .filter(|(_, volume)| volume.z < plate_top && volume.z + volume.height > plate_bottom)
            .peekable();
        if intersecting_z.peek().is_none() {
            return;
        }
        // Even-odd fill preserves the apertures in the compiled plate profile.
        let material = crate::geometry2d::paths(&self.result.plate_contours);
        for (part_id, volume) in intersecting_z {
            if !crate::geometry::overlay(
                &material,
                &crate::geometry2d::polygon_path(&volume.points),
                crate::geometry::BooleanOverlayRule::Intersect,
            )
            .is_empty()
            {
                self.issue(
                    &format!("component-plate:{part_id}"),
                    Severity::Warning,
                    "Component clearance envelope intersects switch plate material. Review the profile aperture and connector access.",
                    vec![part_id.clone(), target_body_id.into()],
                );
            }
        }
    }

    fn collect_suspension_bosses(&mut self, pcb_bottom: f64, floor_z: f64) -> Vec<Mount> {
        let config = self.config;
        let is_tray = compilers::is_tray_architecture(config);
        let is_gasket = compilers::is_gasket_architecture(config);
        let support_height = if is_tray {
            pcb_bottom - floor_z
        } else {
            config.plate_to_pcb - floor_z
        };
        let mut suspension_bosses = Vec::new();
        if !is_gasket && !config.mounts.is_empty() {
            if support_height < 0.0 {
                self.issue(
                    "support-height",
                    Severity::Error,
                    "Suspension mounting requires non-negative standoff height above the case floor; increase bottom foam, battery height, or plate-to-PCB spacing.",
                    config.mounts.iter().map(|m| m.id.clone()).collect(),
                );
            } else {
                for mount in &config.mounts {
                    if support_height == 0.0 {
                        // Zero standoff needs no raised boss or spacer, but keeps the mount hole on bottom.
                        let mut hole = mount.clone();
                        hole.kind = MountKind::Hole;
                        hole.boss_diameter = None;
                        hole.height = None;
                        suspension_bosses.push(hole);
                    } else if mount.boss_diameter.is_none() {
                        self.issue(
                            &format!("support-diameter:{}", mount.id),
                            Severity::Error,
                            "Suspension mounting requires an explicit boss diameter for the mating support.",
                            vec![mount.id.clone()],
                        );
                    } else {
                        let mut support = mount.clone();
                        support.kind = MountKind::Boss;
                        support.height = Some(support_height);
                        suspension_bosses.push(support);
                    }
                }
                if is_tray {
                    self.issue(
                        "pcb-mount-review",
                        Severity::Warning,
                        "Tray support positions require matching PCB mounting holes; mechanical configuration does not modify the electrical board.",
                        config.mounts.iter().map(|m| m.id.clone()).collect(),
                    );
                }
            }
        }
        suspension_bosses
    }

    fn attach_module_case_geometry(&mut self, modules: Vec<crate::model::ResolvedModule>) {
        let (support_findings, support_markers) = crate::modules::attach_case_supports(
            self.document,
            &self.config.board_id,
            &modules,
            &mut self.result.case.bodies,
        );
        self.result.generation_blocked |= !support_findings.is_empty();
        self.result.diagnostics.extend(support_findings);
        self.result.finding_markers.extend(support_markers);
        let (board_support_findings, board_support_markers) = crate::modules::attach_board_supports(
            self.document,
            &self.config.board_id,
            &modules,
            self.result.pcb_reference.as_mut(),
            &mut self.result.case.bodies,
        );
        self.result.generation_blocked |= board_support_findings
            .iter()
            .any(|finding| matches!(&finding.severity, Severity::Error));
        self.result.diagnostics.extend(board_support_findings);
        self.result.finding_markers.extend(board_support_markers);
        // Functional access applies to every world-aligned material layer it intersects,
        // using the same prepared module geometry as preview and exact output.
        for body in &mut self.result.case.bodies {
            if !body.body.pose.is_identity() {
                continue;
            }
            for (idx, opening) in modules.iter().flat_map(|m| &m.openings).enumerate() {
                compilers::push_prism_cut(
                    &mut body.body,
                    &format!("module-opening:{idx}"),
                    ExactRing::from_polygon(&opening.geometry.points),
                    opening.geometry.clone(),
                    Some(FeatureSemantic::PortCutout),
                    None,
                    compilers::LegacyCutDedup::SkipIfPresent,
                );
            }
        }
        self.result.modules = modules;
    }
}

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
/// the fallback finding to seed the assembly diagnostics with (empty when the
/// caller contours stand, or already match the projected fallback).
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
}

impl<'a> ResolvedOutline<'a> {
    fn contours(&self) -> &[Contour] {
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
    let mut frame_contours = match &early_gbo {
        Some(Ok(Some(_))) => Vec::new(),
        _ => resolver.resolve_frame_contours(contours),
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
    let resolved = ResolvedOutline {
        outline,
        input: contours,
    };
    if resolved.outline.is_some() {
        frame_contours = resolver.resolve_frame_contours(resolved.contours());
    }
    let monolithic_tray = compilers::is_monolithic_tray(resolver.config);
    let pcb_carrier_gasket = matches!(
        resolver.config.architecture,
        Some(EnclosureArchitecture::Gasket {
            carrier: GasketCarrier::Pcb,
            ..
        })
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

/// Placement phase: keepout/part placement for the resolved contours,
/// followed by the speculative bezel-expansion probe. Returns the winning
/// frame contours, placement geometry, and probe floor.
fn prepare_and_probe_placement<'doc>(
    resolver: &mut MechanicalResolver<'doc>,
    board: &'doc Board,
    contours: &[Contour],
    frame_contours: Vec<Contour>,
    base_board_contours: Option<&[Contour]>,
    proposals: Option<&mut ClosureProposalCache>,
) -> (Vec<Contour>, PlacementGeometry, f64) {
    let base_diagnostics = resolver.result.diagnostics.clone();
    let placement = resolver.prepare_placement(board, contours, &frame_contours);
    stages::run_bezel_probe(
        resolver,
        board,
        contours,
        frame_contours,
        placement,
        base_board_contours,
        base_diagnostics,
        proposals,
    )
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
) -> Option<(datums::EnclosureDatums, Vec<Contour>)> {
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
                let envelope = part_geometry::battery_keepout(battery, resolver.config.clearance);
                let bounds = crate::geometry2d::points_bounds(&envelope);
                keepouts.battery_ceiling_z(&envelope, bounds, resolver.config.clearance)
            });
    let occupied_floor_z = component_volumes
        .iter()
        .map(|(_, volume)| volume.z)
        .fold(-resolver.config.pcb_thickness, f64::min);
    let datums = datums::EnclosureDatums::solve_with_occupied_and_battery_top(
        resolver.config,
        floor_z,
        occupied_floor_z,
        battery_top_z,
        battery_height,
    );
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
    Some((datums, foam_exclusions))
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
        && matches!(
            resolver.config.mount,
            MechanicalMount::Tray | MechanicalMount::Rigid
        )
        && !seed_flags.sheet
        && !resolver.config.integrated_plate_frame
        && !seed_flags.precision_plate_mount
    {
        resolver.issue(
            "mounts",
            Severity::Warning,
            "No clear suspension mounting points are available; choose supported mounting locations before manufacturing.",
            vec![],
        );
    }
    resolver.check_component_clearances_and_pcb(
        component_volumes,
        pcb_reference_contours,
        (
            datums.pcb_bottom,
            datums.battery_z,
            datums.battery_height,
            datums.floor_z,
        ),
    );
    resolver.collect_suspension_bosses(datums.pcb_bottom, datums.floor_z)
}

/// Foam phase: resolve plate and bottom foam contours against their
/// clearances (battery foam exclusions join the bottom clearances first).
fn resolve_foam_layers(
    resolver: &mut MechanicalResolver<'_>,
    plate_contours: &[Contour],
    plate_foam_clearances: &[Contour],
    contours: &[Contour],
    bottom_foam_clearances: &mut Vec<Contour>,
    foam_exclusions: Vec<Contour>,
) -> (Vec<Contour>, Vec<Contour>) {
    let plate_foam_contours = resolver.resolve_foam(
        plate_contours,
        plate_foam_clearances,
        "plate-foam-clearance",
        "plate-foam",
        resolver.config.plate_foam_thickness,
    );
    bottom_foam_clearances.extend(foam_exclusions);
    let bottom_foam_contours = resolver.resolve_foam(
        contours,
        bottom_foam_clearances,
        "bottom-foam-clearance",
        "bottom-foam",
        resolver.config.bottom_foam_thickness,
    );
    (plate_foam_contours, bottom_foam_contours)
}

/// Compiler output carried from architecture compilation into the joint,
/// port, and finalization phases.
struct CompiledPhase {
    joints: Vec<joints::JointSpec>,
    extra_ports: Vec<ports::AutoPort>,
    pending_exact_shells: Vec<(String, Vec<BodyOp>)>,
    exact_shell_ids: Vec<String>,
    fillet_ops: compilers::exact_lowering::FilletOps,
    all_auto_ports: Vec<ports::AutoPort>,
}

/// Architecture-compilation phase: run the selected compiler plus
/// attachments and merge the compiled enclosure into `resolver.result`.
fn compile_architecture(
    resolver: &mut MechanicalResolver<'_>,
    ctx: &compilers::CompileContext<'_>,
    auto_openings: &[ports::AutoPort],
) -> CompiledPhase {
    let mut compiled = compilers::select_compiler(resolver.config).compile(ctx);
    compilers::attachments::compile_attachments(ctx, &mut compiled);
    let extra_ports = std::mem::take(&mut compiled.extra_ports);
    let pending_exact_shells = std::mem::take(&mut compiled.pending_exact_shells);
    let exact_shell_ids: Vec<_> = pending_exact_shells
        .iter()
        .map(|(id, _)| id.clone())
        .collect();
    let fillet_ops = std::mem::take(&mut compiled.fillet_ops);
    let mut all_auto_ports = auto_openings.to_vec();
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
        pending_exact_shells,
        exact_shell_ids,
        fillet_ops,
        all_auto_ports,
    }
}

/// Joint, port, module-geometry, exact-shell, and sculpting phase. Returns
/// the compiled joints whose PCB requirements finalization consumes.
#[allow(clippy::too_many_arguments)]
fn compile_joints_ports_and_modules(
    resolver: &mut MechanicalResolver<'_>,
    ctx: &compilers::CompileContext<'_>,
    joint_specs: &[joints::JointSpec],
    all_auto_ports: &[ports::AutoPort],
    extra_ports: &[ports::AutoPort],
    gasket: bool,
    modules: Vec<crate::model::ResolvedModule>,
    pending_exact_shells: Vec<(String, Vec<BodyOp>)>,
    fillet_ops: &mut compilers::exact_lowering::FilletOps,
) -> joints::CompiledJoints {
    let mut compiled_joints =
        joints::compile_joints(joint_specs, &resolver.result.case.bodies, resolver.config);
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
        ports::fit_openings(
            &mut resolver.result.case.bodies,
            all_auto_ports,
            &resolver.config.attachments.port_inserts,
            gasket,
            &mut resolver.result.diagnostics,
        );
        ports::apply_extra_ports(
            &mut resolver.result.case.bodies,
            extra_ports,
            &resolver.config.attachments.port_inserts,
            gasket,
            &mut resolver.result.diagnostics,
        );
        compilers::top_windows::apply(
            resolver.document,
            resolver.config,
            &mut resolver.result.case.bodies,
            &mut resolver.result.diagnostics,
        );
    }
    resolver.attach_module_case_geometry(modules);
    let lowering_findings = compilers::two_piece::lower_pending_exact_shells(
        &mut resolver.result.case.bodies,
        pending_exact_shells,
    );
    for finding in lowering_findings {
        if finding.severity == Severity::Error {
            resolver.result.generation_blocked = true;
        }
        resolver.result.diagnostics.push(finding);
    }
    for shell in &mut resolver.result.case.bodies {
        if matches!(
            shell.body.effective_role(),
            BodyRole::BottomCase | BodyRole::TopCase | BodyRole::MidLayer
        ) && shell.body.pcb_source.is_none()
            && let Err(message) = compilers::exact_lowering::ensure_ops_shell(shell, fillet_ops)
        {
            resolver.result.generation_blocked = true;
            resolver.result.diagnostics.push(Finding {
                id: format!("mechanical:shell-lowering:{}", shell.body.id),
                severity: Severity::Error,
                scope: Scope::Case,
                message,
                target_ids: vec![shell.body.id.clone()],
            });
        }
    }
    compilers::sculpting::compile_sculpting(
        ctx,
        &mut resolver.result.case.bodies,
        &mut resolver.result.diagnostics,
        fillet_ops,
    );
    compiled_joints
}

/// Finalization phase: assembly preparation/DFM/descriptors, then plate
/// publication (fillet ops and exact-shell cavity-radius clearing) on both
/// the assembly bodies and the retained prepared IR. Fills the finalize
/// timing fields and returns the prepared IR.
#[allow(clippy::too_many_arguments)]
fn finalize_and_publish_plate(
    resolver: &mut MechanicalResolver<'_>,
    contours: &[Contour],
    compiled_joints: &joints::CompiledJoints,
    component_volumes: &[(String, CaseOpening)],
    part_volume_count: usize,
    retain_preparation: bool,
    now_ms: &impl Fn() -> f64,
    stage4_start: f64,
    timings: &mut MechanicalStageTimings,
    fillet_ops: &mut compilers::exact_lowering::FilletOps,
    exact_shell_ids: &[String],
) -> Option<PreparedCaseAssemblyIR> {
    let mut prepared = construction::finalize_assembly(
        resolver,
        contours,
        &compiled_joints.pcb_requirements,
        &component_volumes[..part_volume_count],
        retain_preparation,
        now_ms,
        timings,
    );
    // Publish the compiled plate after the nominal mount checks, which also
    // validate shell closure sites outside the clipped switch plate.
    let plate_start = now_ms();
    resolver.finalize_plate(component_volumes);
    let publish_ops = |body: &mut CaseBody| {
        fillet_ops.apply(body);
        if exact_shell_ids.contains(&body.id) {
            // Sampled contours need the tool radius for DFM. The published
            // exact rings carry it in their arcs.
            body.cavity_corner_radius = None;
        }
    };
    for entry in &mut resolver.result.case.bodies {
        publish_ops(&mut entry.body);
    }
    if let Some(prepared) = &mut prepared {
        for entry in &mut prepared.bodies {
            publish_ops(&mut entry.body);
        }
    }
    let finalize_end = now_ms();
    timings.finalize_plate_ms = (finalize_end - plate_start).max(0.0);
    timings.finalize_ms = (finalize_end - stage4_start).max(0.0);
    prepared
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
    let stage1_start = now_ms();
    let stage1_only = || MechanicalStageTimings {
        outline_and_placement_ms: (now_ms() - stage1_start).max(0.0),
        ..Default::default()
    };
    let retain_preparation = accepted.is_some();
    let accepted_outline = accepted
        .as_ref()
        .and_then(|case| case.outline)
        .map(|outline| (outline, contours));
    let mut proposals = accepted.map(|case| case.proposals);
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
    )
    else {
        return (resolver.result, None, stage1_only());
    };
    let contours = resolved_outline.contours();
    let base_board_contours = resolved_outline.base_board_contours();
    let (frame_contours, placement, floor_z) = prepare_and_probe_placement(
        &mut resolver,
        board,
        contours,
        frame_contours,
        base_board_contours,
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
    let Some((datums, foam_exclusions)) = resolve_battery_and_datums(
        &mut resolver,
        &mut keepouts,
        &component_volumes,
        floor_z,
        contours,
    ) else {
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
    let gasket = seed_flags.gasket;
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
    let (plate_foam_contours, bottom_foam_contours) = resolve_foam_layers(
        &mut resolver,
        &plate_contours,
        &plate_foam_clearances,
        contours,
        &mut bottom_foam_clearances,
        foam_exclusions,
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
    };
    let mut compiled_phase = compile_architecture(&mut resolver, &ctx, &auto_openings);

    // Stage 3: Joint Compilation, Ports, and Module Case Geometry.
    let stage3_start = now_ms();
    let compile_ms = (stage3_start - stage2_start).max(0.0);
    let compiled_joints = compile_joints_ports_and_modules(
        &mut resolver,
        &ctx,
        &compiled_phase.joints,
        &compiled_phase.all_auto_ports,
        &compiled_phase.extra_ports,
        gasket,
        modules.modules,
        std::mem::take(&mut compiled_phase.pending_exact_shells),
        &mut compiled_phase.fillet_ops,
    );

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
        &compiled_joints,
        &component_volumes,
        part_volume_count,
        retain_preparation,
        &now_ms,
        stage4_start,
        &mut timings,
        &mut compiled_phase.fillet_ops,
        &compiled_phase.exact_shell_ids,
    );
    // Plate finalization updates separate contours and findings. The case IR
    // that finalization prepared is the one returned with the assembly.
    (resolver.result, prepared, timings)
}
