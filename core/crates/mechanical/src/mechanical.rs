//! Stateless mechanical assembly resolution. Explicit profiles are the geometry authority.
use crate::model::*;
pub use boardstudio_model::mechanical::change;
pub mod clearance;
pub mod edit;
pub mod features;
mod gasket;
pub mod halves;
pub mod inputs;
pub mod live_interference;
pub mod rules;
pub use boardstudio_model::mechanical::pair;
pub use change::{MechanicalChange, MechanicalEdit, MechanicalTarget};
pub use edit::{MechanicalEditDisposition, evaluate_edit};
pub use inputs::{MechanicalInputs, effective_inputs};
pub use live_interference::{
    DragTarget, LiveBlockerKind, LiveClearanceSnapshot, LiveInterference, MAX_LIVE_HITS,
    MarkerPose, build_live_snapshot, evaluate_drag,
};

mod compilers;
pub(crate) use compilers::is_monolithic_tray;
mod construction;
mod datums;
pub(crate) mod dfm;
mod foam;
mod joints;
mod keepouts;
mod outline_prep;
mod part_geometry;
pub use part_geometry::{battery_keepout, resized_battery_exit};
mod placement;
pub use placement::ClosureProposalCache;
mod ports;
pub use ports::{auto_port_candidates, part_mounting_candidates};
mod profiles;
mod stack;
mod stages;

use foam::{
    FoamClearanceCache, add_foam_clearance, fallback_foam_geometry, subtract_foam_exclusions,
};
use keepouts::{KeepoutKind, KeepoutMap};
use part_geometry::{BatterySpace, PartGeometry, resolve_battery_space};
use stack::{
    dimensions_are_valid, frame_dimensions_are_valid, resolve_foam_contours, resolve_profiles,
};

pub use crate::geometry2d::inside_outline;
pub(super) use crate::geometry2d::{
    FloatPath, FloatShapes, convex_hull as convex_envelope, same_ring,
};

use outline_prep::{PlacementGeometry, gasket_board_outline, preview_automatic_battery};
pub use profiles::{
    DEFAULT_BOTTOM_FOAM_THICKNESS, default_gasket_layout, default_internal_gasket,
    default_layer_process, default_material, default_plate_foam_thickness, default_plate_thickness,
    generator_switch_family, mounting_datum,
};
use profiles::{
    effective_family, empty_assembly, inferred_switch_family, is_legacy_mx_stabilizer,
    is_switch_position, material_is_valid, normalize_process_profile, normalized_processes,
    supports_both_choc_versions, switch_mounting_datum, transform_part_points,
};
pub(crate) use profiles::{plate_case_ir, propose_mounts};

pub(super) struct MechanicalResolver<'a> {
    pub(super) document: &'a ProjectDoc,
    pub(super) config: &'a MechanicalConfiguration,
    pub(super) result: MechanicalAssembly,
}

impl<'a> MechanicalResolver<'a> {
    pub(super) fn issue(
        &mut self,
        id: &str,
        severity: Severity,
        message: &str,
        targets: Vec<String>,
    ) {
        if severity == Severity::Error {
            self.result.generation_blocked = true;
        }
        self.result.diagnostics.push(Finding {
            id: format!("mechanical:{id}"),
            severity,
            scope: Scope::Case,
            message: message.into(),
            target_ids: targets,
        });
    }

    fn resolve_frame_contours_with_offset(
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

    fn resolve_frame_contours(&mut self, contours: &[Contour]) -> Vec<Contour> {
        self.resolve_frame_contours_with_offset(contours, 0.0)
    }

    fn validate_base_inputs(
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

    fn collect_module_and_hardware(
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
            for support in crate::modules::resolved_mount_supports(instance, module) {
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

    fn prepare_placement(
        &mut self,
        board: &Board,
        contours: &[Contour],
        frame_contours: &[Contour],
    ) -> PlacementGeometry {
        keepouts::build_keepouts(self, board, contours, frame_contours)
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
        // Even-odd fill preserves the apertures in the compiled plate profile.
        let material = crate::geometry2d::paths(&self.result.plate_contours);
        for (part_id, volume) in component_volumes {
            if volume.z < plate_top
                && volume.z + volume.height > plate_bottom
                && !crate::geometry::overlay(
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

pub fn resolve(document: &ProjectDoc, contours: &[Contour]) -> MechanicalAssembly {
    resolve_inner(document, contours, None).0
}

/// Resolve a projected document with the accepted outline and project-owned proposals.
pub fn resolve_accepted(
    document: &ProjectDoc,
    contours: &[Contour],
    outline: Option<&CaseOutlineProjection>,
    proposals: &mut ClosureProposalCache,
) -> (MechanicalAssembly, Option<PreparedCaseAssemblyIR>) {
    resolve_inner(
        document,
        contours,
        Some(AcceptedCase { outline, proposals }),
    )
}

struct AcceptedCase<'a> {
    outline: Option<&'a CaseOutlineProjection>,
    proposals: &'a mut ClosureProposalCache,
}

fn resolve_inner(
    document: &ProjectDoc,
    contours: &[Contour],
    accepted: Option<AcceptedCase<'_>>,
) -> (MechanicalAssembly, Option<PreparedCaseAssemblyIR>) {
    let retain_preparation = accepted.is_some();
    let accepted_outline = accepted
        .as_ref()
        .and_then(|case| case.outline)
        .map(|outline| (outline, contours));
    let proposals = accepted.map(|case| case.proposals);
    let mut diagnostics = Vec::new();
    let fallback;
    let contours = if let Some(config) = &document.mechanical
        && (contours.is_empty()
            || (!document
                .boards
                .iter()
                .any(|board| board.id == config.board_id && !board.outline_ids.is_empty())
                && !document
                    .board_outlines
                    .iter()
                    .any(|outline| outline.board_id == config.board_id)))
    {
        fallback = inputs::fallback_case_contours(document, &config.board_id);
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
            &fallback
        } else {
            contours
        }
    } else {
        contours
    };
    let mut result = empty_assembly(document.revision, contours);
    result.diagnostics = diagnostics;
    let Some(config) = &document.mechanical else {
        return (result, None);
    };
    let (mut effective_config, incompatible_switches) =
        stages::select_effective_config(document, config);
    let mut resolver = MechanicalResolver {
        document,
        config: &effective_config,
        result,
    };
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
    let Some(board) = resolver.validate_base_inputs(contours, incompatible_switches) else {
        return (resolver.result, None);
    };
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
            return (resolver.result, None);
        }
    };
    let (contours, base_board_contours) = outline.as_ref().map_or((contours, None), |outline| {
        let base = outline.base_board_contours.as_ref();
        (
            outline.board_contours.as_ref(),
            (!base.is_empty()).then_some(base),
        )
    });
    if outline.is_some() {
        frame_contours = resolver.resolve_frame_contours(contours);
    }
    let monolithic_tray = compilers::is_monolithic_tray(resolver.config);
    let pcb_carrier_gasket = matches!(
        resolver.config.architecture,
        Some(EnclosureArchitecture::Gasket {
            carrier: GasketCarrier::Pcb,
            ..
        })
    );
    if let Some(base) = base_board_contours
        && (pcb_carrier_gasket || monolithic_tray)
    {
        resolver.result.plate_contours = base.to_vec();
    }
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
    let Some(BatterySpace {
        height: battery_height,
        foam_exclusions,
    }) = resolve_battery_space(&mut resolver, contours)
    else {
        return (resolver.result, None);
    };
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
    let sheet = seed_flags.sheet;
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
    if resolver.config.mounts.is_empty()
        && matches!(
            resolver.config.mount,
            MechanicalMount::Tray | MechanicalMount::Rigid
        )
        && !sheet
        && !resolver.config.integrated_plate_frame
        && !precision_plate_mount
    {
        resolver.issue(
            "mounts",
            Severity::Warning,
            "No clear suspension mounting points are available; choose supported mounting locations before manufacturing.",
            vec![],
        );
    }
    resolver.check_component_clearances_and_pcb(
        &component_volumes,
        pcb_reference_contours,
        (
            datums.pcb_bottom,
            datums.battery_z,
            datums.battery_height,
            datums.floor_z,
        ),
    );
    let suspension_bosses = resolver.collect_suspension_bosses(datums.pcb_bottom, datums.floor_z);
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
    let mut compiled = compilers::select_compiler(resolver.config).compile(&ctx);
    compilers::attachments::compile_attachments(&ctx, &mut compiled);
    let extra_ports = std::mem::take(&mut compiled.extra_ports);
    let pending_exact_shells = std::mem::take(&mut compiled.pending_exact_shells);
    let mut all_auto_ports = auto_openings.clone();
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

    // Stage 3: Joint Compilation, Ports, and Module Case Geometry.
    let compiled_joints = joints::compile_joints(
        &compiled.joints,
        &resolver.result.case.bodies,
        resolver.config,
    );
    joints::apply_compiled_joints(&mut resolver.result.case.bodies, &compiled_joints);
    resolver
        .result
        .generated_hardware
        .extend(compiled_joints.hardware);
    for finding in compiled_joints.diagnostics {
        if finding.severity == Severity::Error {
            resolver.result.generation_blocked = true;
        }
        resolver.result.diagnostics.push(finding);
    }
    if !resolver.result.generation_blocked {
        ports::fit_openings(
            &mut resolver.result.case.bodies,
            &all_auto_ports,
            &resolver.config.attachments.port_inserts,
            gasket,
            &mut resolver.result.diagnostics,
        );
        ports::apply_extra_ports(
            &mut resolver.result.case.bodies,
            &extra_ports,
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
    resolver.attach_module_case_geometry(modules.modules);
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
    compilers::sculpting::compile_sculpting(
        &ctx,
        &mut resolver.result.case.bodies,
        &mut resolver.result.diagnostics,
    );

    // Stage 4 & 5: Preparation, DFM, Descriptors, and Requirements.
    let prepared = construction::finalize_assembly(
        &mut resolver,
        contours,
        &compiled_joints.pcb_requirements,
        &component_volumes[..part_volume_count],
        retain_preparation,
    );
    // Publish the compiled plate after the nominal mount checks, which also
    // validate shell closure sites outside the clipped switch plate.
    resolver.finalize_plate(&component_volumes);
    // Plate finalization updates separate contours and findings. The case IR
    // that finalization prepared is the one returned with the assembly.
    (resolver.result, prepared)
}

/// FNV-1a hash over outline points plus the offset, so cache lookups reject
/// mismatches on one `u64` compare before paying for slice equality.
fn expanded_outline_cache_hash(contours: &[Contour], amount_bits: u64) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    let mut mix = |bits: u64| {
        hash ^= bits;
        hash = hash.wrapping_mul(0x100000001b3);
    };
    mix(amount_bits);
    for contour in contours {
        mix(contour.hole as u64);
        mix(contour.points.len() as u64);
        for point in &contour.points {
            mix(point.x.to_bits());
            mix(point.y.to_bits());
        }
    }
    hash
}

pub fn expanded_outline(
    contours: &[Contour],
    amount: f64,
    revision: u64,
) -> Result<Vec<Contour>, String> {
    use std::cell::RefCell;
    use std::collections::VecDeque;

    type CacheKey = (Vec<Contour>, u64);
    type CacheEntry = (u64, CacheKey, Result<Vec<Contour>, String>);
    thread_local! {
        static EXPANDED_OUTLINE_CACHE: RefCell<VecDeque<CacheEntry>> =
            const { RefCell::new(VecDeque::new()) };
    }
    let amount_bits = if amount == 0.0 {
        0.0_f64.to_bits()
    } else {
        amount.to_bits()
    };
    let hash = expanded_outline_cache_hash(contours, amount_bits);
    if let Some(hit) = EXPANDED_OUTLINE_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let pos = cache
            .iter()
            .position(|(cached_hash, (cached_contours, cached_bits), _)| {
                *cached_hash == hash
                    && *cached_bits == amount_bits
                    && cached_contours.as_slice() == contours
            })?;
        let entry = cache.remove(pos)?;
        let result = entry.2.clone();
        cache.push_back(entry);
        Some(result)
    }) {
        return hit;
    }

    // Direct kernel offset of the outer contours, mirroring the old
    // dummy-body `case::prepare` clearance path (including its zero-amount
    // cleaning and `mechanical-frame-outline` diagnostics); holes pass
    // through unoffset, as before.
    let outers: Vec<Contour> = contours.iter().filter(|c| !c.hole).cloned().collect();
    let result = crate::case::offset_outer_contours(&outers, amount, "mechanical-frame-outline")
        .map(|mut expanded| {
            expanded.extend(contours.iter().filter(|c| c.hole).cloned());
            expanded
        });
    let _ = revision;
    EXPANDED_OUTLINE_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() >= 32 {
            cache.pop_front();
        }
        cache.push_back((hash, (contours.to_vec(), amount_bits), result.clone()));
    });
    result
}

/// Bundled fit geometry with documented switch dimensions.
pub fn builtin_profile(
    definition_id: String,
    source: MechanicalBuiltinProfile,
    plate_to_pcb: f64,
) -> Result<MechanicalPartProfile, String> {
    use boardstudio_core_kicad_source::mechanical_extract::{
        MechanicalPurpose, PurposeMapping, extract, pcb_mounting_holes, plate_cutout_contours,
        profile_source,
    };
    if !plate_to_pcb.is_finite() || plate_to_pcb <= 0.0 {
        return Err("Profile engagement must be positive finite millimetres".into());
    }
    let (name, source_text, family, square_cutout) = match source {
        MechanicalBuiltinProfile::MxSwitch => (
            "SW_MX_1u",
            None,
            Some(MechanicalSwitchFamily::Mx),
            Some((14.0, 1.5, Vec2 { x: 1.4, y: 1.6 })),
        ),
        MechanicalBuiltinProfile::ChocV1Switch => (
            "Kailh PG1350 Choc v1",
            None,
            Some(MechanicalSwitchFamily::ChocV1),
            Some((14.0, 1.3, Vec2 { x: 1.2, y: 1.4 })),
        ),
        MechanicalBuiltinProfile::ChocV2Switch => (
            "Kailh PG1353 Choc v2",
            None,
            Some(MechanicalSwitchFamily::ChocV2),
            Some((14.0, 1.5, Vec2 { x: 1.4, y: 1.6 })),
        ),
        MechanicalBuiltinProfile::GateronLowProfileSwitch => (
            "Gateron KS-27 / KS-33",
            None,
            Some(MechanicalSwitchFamily::GateronLowProfile),
            Some((14.0, 1.2, Vec2 { x: 1.2, y: 1.2 })),
        ),
        MechanicalBuiltinProfile::MxStab2u => (
            "STAB_MX_2u",
            Some(include_str!(
                "../../../tests/fixtures/mechanical/STAB_MX_2u.kicad_mod"
            )),
            None,
            None,
        ),
        MechanicalBuiltinProfile::MxStab625u => (
            "STAB_MX_6.25u",
            Some(include_str!(
                "../../../tests/fixtures/mechanical/STAB_MX_6.25u.kicad_mod"
            )),
            None,
            None,
        ),
    };
    let is_library_geometry = source_text.is_some();
    let mut source_geometry = None;
    let mut pcb_holes = None;
    let cutouts = if let Some(source_text) = source_text {
        let raw = extract(source_text, &[]).map_err(|e| format!("{e:?}"))?;
        let mappings: Vec<_> = raw
            .primitives
            .iter()
            .filter_map(|primitive| {
                let purpose = if primitive.layer.as_deref() == Some("Eco2.User") {
                    MechanicalPurpose::PlateCutout
                } else if matches!(
                    &primitive.geometry,
                    MechanicalShape::Drill {
                        plated: Some(false),
                        ..
                    }
                ) {
                    MechanicalPurpose::ElectricalPcbMountingHole
                } else {
                    return None;
                };
                Some(PurposeMapping {
                    source_id: Some(primitive.id.clone()),
                    kind: None,
                    layer: None,
                    purpose,
                })
            })
            .collect();
        let geometry = extract(source_text, &mappings).map_err(|e| format!("{e:?}"))?;
        source_geometry =
            Some(profile_source(source_text, &mappings).map_err(|e| format!("{e:?}"))?);
        pcb_holes = Some(pcb_mounting_holes(&geometry).map_err(|e| format!("{e:?}"))?);
        plate_cutout_contours(&geometry, 0.005).map_err(|e| format!("{e:?}"))?
    } else if let Some((width, _, _)) = square_cutout {
        vec![crate::geometry2d::centered_rect(Vec2 { x: width, y: width }).to_vec()]
    } else {
        Vec::new()
    };
    if cutouts.is_empty() {
        return Err("Bundled profile has no mapped plate contours".into());
    }
    let supported_thickness = if let Some((_, _, range)) = square_cutout {
        Some(range)
    } else if family == Some(MechanicalSwitchFamily::Mx) {
        Some(Vec2 { x: 1.4, y: 1.6 })
    } else {
        None
    };
    let manufacturer_source = match family {
        Some(MechanicalSwitchFamily::Mx) => {
            "Cherry MX datasheet: https://datasheet.octopart.com/MX1A-11NW-Cherry-datasheet-34676.pdf; 5.0 mm nominal mounting datum; 1.5 mm nominal plate"
        }
        Some(MechanicalSwitchFamily::ChocV1) => {
            "Kailh PG1350 drawing CPG135001D01-16: https://m.kailhswitch.com/Content/upload/pdf/202215927/CPG135001D01-16.pdf?rnd=121; 3.5 mm mounting datum; 1.3 mm nominal plate"
        }
        Some(MechanicalSwitchFamily::ChocV2) => {
            "Kailh PG1353 drawing CPG135301D03: https://www.kailhswitch.com/Content/upload/pdf/202015927/PG135301D03.pdf; 5.0 mm mounting datum; 1.5 mm nominal plate"
        }
        Some(MechanicalSwitchFamily::GateronLowProfile) => {
            "BoardStudio KS-27 / KS-33 fit baseline: 4.0 mm mounting datum, 1.2 mm nominal plate"
        }
        None => "",
    };
    Ok(MechanicalPartProfile {
        source_geometry,
        pcb_holes,
        clearance_volumes: None,
        openings: None,
        clearances: None,
        switch_family: family,
        socket: None,
        definition_id,
        source: if is_library_geometry {
            format!(
                "marbastlib@6b0a9a73f579e377816d60b58eac2b3252de7868:footprints/marbastlib-mx.pretty/{name}.kicad_mod:CERN-OHL-P-2.0:Eco2.User; chord deviation <=0.005mm; {manufacturer_source}; PCB-mount stabilizers only"
            )
        } else {
            format!("{manufacturer_source}; Board Studio standard 14 x 14 mm plate opening")
        },
        cutouts,
        plate_to_pcb,
        supported_thickness,
    })
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod plate_clearance_tests {
    use super::*;
    use crate::test_support::{
        configuration, definition, part_at, profile, rectangle, switch_document,
    };

    #[test]
    fn component_plate_warning_requires_overlap_with_clipped_material_in_xy_and_z() {
        let mut document = switch_document(
            vec![
                part_at("in-cutout", "aperture", 20.0, 20.0),
                part_at("across-cutout-edge", "tall", 17.0, 20.0),
                part_at("outside-clipped-plate", "tall", -1.0, 20.0),
                part_at("below-plate", "short", 30.0, 20.0),
            ],
            ["aperture", "tall", "short"]
                .map(|id| definition(id, "custom", None))
                .to_vec(),
        );
        let mut config = configuration("board");
        config.architecture = Some(EnclosureArchitecture::TwoPiece {
            spec: TwoPieceSpec {
                bezel_top_height: 8.0,
                bezel_margin: 2.0,
                parting_seam_z: None,
                lip: None,
                blocker: None,
            },
        });
        config.closure_mounts = Some(vec![]);
        config.plate_foam_thickness = 0.0;
        config.profiles = [("aperture", 5.0), ("tall", 5.0), ("short", 3.5)]
            .map(|(id, height)| {
                let mut profile = profile(id);
                profile.clearance_volumes = Some(vec![CaseOpening {
                    points: rectangle(-0.5, -0.5, 0.5, 0.5).points,
                    z: 0.0,
                    height,
                }]);
                profile
            })
            .to_vec();
        config.profiles[0].cutouts = vec![rectangle(-3.0, -3.0, 3.0, 3.0).points];
        document.mechanical = Some(config);

        let assembly = resolve(&document, &[rectangle(0.0, 0.0, 40.0, 40.0)]);
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        let warnings: Vec<_> = assembly
            .diagnostics
            .iter()
            .filter(|finding| finding.id.starts_with("mechanical:component-plate:"))
            .collect();
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert_eq!(warnings[0].severity, Severity::Warning);
        assert_eq!(warnings[0].target_ids, ["across-cutout-edge", "plate"]);
    }

    #[test]
    fn integrated_plate_preserves_component_plate_interference_warning() {
        let mut document = switch_document(
            vec![part_at("tall-part", "tall", 20.0, 20.0)],
            vec![definition("tall", "connector", None)],
        );
        let mut config = configuration("board");
        config.mount = MechanicalMount::Rigid;
        config.architecture = Some(EnclosureArchitecture::IntegratedPlate {
            two_piece: TwoPieceSpec {
                bezel_top_height: 8.0,
                bezel_margin: 1.5,
                parting_seam_z: Some(3.0),
                lip: None,
                blocker: None,
            },
        });
        let mut tall_profile = profile("tall");
        tall_profile.clearance_volumes = Some(vec![CaseOpening {
            points: rectangle(-1.0, -1.0, 1.0, 1.0).points,
            z: 0.0,
            height: 5.0,
        }]);
        config.profiles = vec![tall_profile];
        document.mechanical = Some(config);

        let assembly = resolve(&document, &[rectangle(0.0, 0.0, 40.0, 40.0)]);
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        assert!(
            assembly
                .diagnostics
                .iter()
                .any(|f| f.id == "mechanical:component-plate:tall-part"
                    && f.severity == Severity::Warning),
            "integrated plate must warn on tall component intersecting switch web: {:?}",
            assembly.diagnostics
        );
    }
}
