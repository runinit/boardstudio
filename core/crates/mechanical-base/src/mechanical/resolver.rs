//! Core `MechanicalResolver` stage helpers (validation, placement, clearances, plate, and modules).
use crate::model::*;

use super::datums;
use super::keepouts::{KeepoutKind, KeepoutMap};
use super::outline_prep::{self, PlacementGeometry};
use super::part_geometry;
use super::profiles::plate_case_ir;
use super::stack::{dimensions_are_valid, resolve_foam_contours};
use super::types::{MechanicalResolver, push_subtract_prism};

impl<'a> MechanicalResolver<'a> {
    pub fn validate_base_inputs(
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
        if !mounts_geometry_valid(config) {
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
        if super::rules::integrated_plate_frame(config) && config.method == PlateMethod::PcbFr4 {
            self.issue(
                "fr4-integrated-frame",
                Severity::Error,
                "A planar PCB-FR4 plate cannot encode an integrated case rim.",
                vec!["plate".into()],
            );
        }
        if config
            .architecture
            .gasket_compression()
            .is_some_and(|compression| {
                let travel = compression.downward_travel_mm;
                !(travel.is_finite() && travel > 0.0 && travel < config.plate_to_pcb)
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

    pub fn validate_stabilizer_overrides(&mut self, board: &Board) {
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

    pub fn resolve_foam(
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

    pub fn prepare_placement(
        &mut self,
        board: &Board,
        contours: &[Contour],
        frame_contours: &[Contour],
    ) -> PlacementGeometry {
        outline_prep::build_keepouts(self, board, contours, frame_contours)
    }

    pub fn check_component_clearances_and_pcb(
        &mut self,
        component_volumes: &[(String, CaseOpening)],
        pcb_reference_contours: Vec<Contour>,
        (pcb_bottom, battery_z, battery_height, floor_z): (f64, f64, f64, f64),
    ) {
        self.check_component_clearances_and_pcb_with_gasket(
            component_volumes,
            pcb_reference_contours,
            (pcb_bottom, battery_z, battery_height, floor_z, 0.0),
        );
    }

    /// [`Self::check_component_clearances_and_pcb`] including the downward
    /// gasket travel the PCB-mounted components sweep through during closure.
    pub fn check_component_clearances_and_pcb_with_gasket(
        &mut self,
        component_volumes: &[(String, CaseOpening)],
        pcb_reference_contours: Vec<Contour>,
        (pcb_bottom, battery_z, battery_height, floor_z, battery_gasket_clearance): (
            f64,
            f64,
            f64,
            f64,
            f64,
        ),
    ) {
        let config = self.config;
        let battery_envelope = config.battery.as_ref().map(|battery| {
            let sloped = part_geometry::sloped_plane_for_battery(config, battery);
            part_geometry::effective_battery_keepout(battery, sloped.as_ref(), config.clearance)
        });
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
            // Gasket compression drags the PCB and its soldered components
            // down by `battery_gasket_clearance` relative to the case pocket.
            if volume.z - battery_gasket_clearance < battery_top.min(pcb_bottom) - 1e-6
                && volume.z + volume.height > battery_z + 1e-6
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
        let mut reference = plate_case_ir(
            self.document.revision,
            "pcb-reference",
            "PCB reference",
            &config.board_id,
            Some(pcb_bottom),
            config.pcb_thickness,
            pcb_reference_contours,
        );
        // The PCB reference is a flat plate over its z/thickness so kernel
        // preparation accepts it, mirroring the nominal PCB reference.
        reference.body.ops = crate::case::grouped_extrude_ops(
            &reference.contours,
            "pcb-reference",
            "plate",
            pcb_bottom,
            pcb_bottom + config.pcb_thickness,
        )
        .unwrap_or_default();
        if reference.body.ops.len() > 1 {
            reference.body.allow_multi_shell = true;
        }
        self.result.pcb_reference = Some(reference);
    }

    /// Cuts switch-plate apertures for front-mounted non-switch components
    /// (MCUs, encoders, tall connectors, explicit `clearance_volumes`) whose
    /// physical envelope intersects or sits above the plate via a socket/stack.
    pub fn cut_component_plate_openings(&mut self, part_volumes: &[(String, CaseOpening)]) {
        if part_volumes.is_empty() {
            return;
        }
        let Some(board) = self
            .document
            .boards
            .iter()
            .find(|board| board.id == self.config.board_id)
        else {
            return;
        };
        let definitions: std::collections::HashMap<&str, &PartDefinition> = self
            .document
            .definitions
            .iter()
            .map(|definition| (definition.id.as_str(), definition))
            .collect();
        let parts_by_id: std::collections::HashMap<&str, &Part> = self
            .document
            .parts
            .iter()
            .filter(|part| board.part_ids.contains(&part.id) && !part.is_visual_only())
            .map(|part| (part.id.as_str(), part))
            .collect();
        let clearance = self.config.clearance.max(0.15);

        for body_ir in self
            .result
            .case
            .bodies
            .iter_mut()
            .filter(|entry| entry.body.role == BodyRole::Plate)
        {
            let (plate_bottom, plate_top) = datums::plate_stock_range(&body_ir.body);
            let plate_paths = crate::geometry2d::paths(&body_ir.contours);
            for (part_id, volume) in part_volumes {
                let Some(&part) = parts_by_id.get(part_id.as_str()) else {
                    continue;
                };
                let Some(&definition) = definitions.get(part.definition_id.as_str()) else {
                    continue;
                };
                if super::profiles::is_switch_position(part, definition)
                    || !super::clearance::resolve_top_interfaces(part, definition).is_empty()
                {
                    continue;
                }
                let has_explicit_cutouts = self
                    .config
                    .profiles
                    .iter()
                    .find(|profile| profile.definition_id == part.definition_id)
                    .is_some_and(|profile| !profile.cutouts.is_empty());
                if has_explicit_cutouts {
                    continue;
                }
                let band = super::keepouts::component_band(part, definition);
                let has_front_riser = band == super::keepouts::Band::PcbTop
                    && (part
                        .socket_kind()
                        .or_else(|| definition.socket_kind())
                        .is_some_and(|socket| socket.standoff_height_mm() > 0.0)
                        || part.stacked_on().is_some());
                let lower_z = if has_front_riser { 0.0 } else { volume.z };
                if !(lower_z < plate_top - 1e-6 && volume.z + volume.height > plate_bottom + 1e-6) {
                    continue;
                }
                let mut ccw = volume.points.clone();
                if polygon_signed_area(&ccw) < 0.0 {
                    ccw.reverse();
                }
                let Ok(rings) = crate::case::offset_polygon(&ccw, clearance, "plate") else {
                    continue;
                };
                for ring in rings.into_iter().filter(|ring| ring.len() >= 3) {
                    if crate::geometry::overlay(
                        &plate_paths,
                        &vec![crate::geometry2d::polygon_path(&ring)],
                        crate::geometry::BooleanOverlayRule::Intersect,
                    )
                    .is_empty()
                    {
                        continue;
                    }
                    push_subtract_prism(
                        &mut body_ir.body,
                        &format!("component-cutout:{part_id}"),
                        ExactRing::from_polygon(&ring),
                        plate_bottom,
                        plate_top,
                        Some(FeatureSemantic::AccessHole),
                    );
                }
            }
        }
    }

    /// Recomputes `result.plate_contours` by subtracting through-openings from
    /// the compiled `plate` body so `mechanical_checks`, DFM, and FR4 export match CAD.
    pub fn sync_plate_contours_from_openings(&mut self) -> Option<(f64, f64)> {
        let plate = self
            .result
            .case
            .bodies
            .iter()
            .find(|entry| entry.body.role == BodyRole::Plate)?;
        let mut resolved = plate.contours.clone();
        let (plate_bottom, plate_top) = datums::plate_stock_range(&plate.body);
        let spans_plate =
            |z_min: f64, z_max: f64| z_min <= plate_bottom + 1e-6 && z_max >= plate_top - 1e-6;
        let clips: Vec<Vec<crate::geometry2d::FloatPath>> = plate
            .body
            .ops
            .iter()
            .filter_map(|op| match op {
                BodyOp::SubtractPrism {
                    ring, z_min, z_max, ..
                } if spans_plate(*z_min, *z_max) => {
                    let sampled = crate::geometry::tessellate_exact_ring(ring, 0.05);
                    let path: crate::geometry2d::FloatPath =
                        sampled.iter().map(|p| [p.x, p.y]).collect();
                    Some(vec![crate::geometry::ensure_ccw(&path)])
                }
                _ => None,
            })
            .collect();
        if !clips.is_empty() {
            let subject: Vec<crate::geometry2d::FloatPath> = resolved
                .iter()
                .map(|contour| {
                    let path: crate::geometry2d::FloatPath =
                        contour.points.iter().map(|p| [p.x, p.y]).collect();
                    if contour.hole {
                        crate::geometry::ensure_cw(&path)
                    } else {
                        crate::geometry::ensure_ccw(&path)
                    }
                })
                .collect();
            resolved =
                crate::geometry2d::shapes_ref_to_contours(&crate::geometry::overlay_non_zero(
                    &subject,
                    &clips,
                    crate::geometry::BooleanOverlayRule::Difference,
                ));
        }
        self.result.plate_contours = resolved;
        Some((plate_bottom, plate_top))
    }

    pub fn finalize_plate(&mut self, component_volumes: &[(String, CaseOpening)]) {
        let (plate_bottom, plate_top, target_body_id) =
            if let Some((plate_bottom, plate_top)) = self.sync_plate_contours_from_openings() {
                (plate_bottom, plate_top, "plate")
            } else if super::rules::integrated_plate_frame(self.config)
                && self
                    .result
                    .case
                    .bodies
                    .iter()
                    .any(|entry| entry.body.role == BodyRole::TopCase)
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

    pub fn collect_suspension_bosses(&mut self, pcb_bottom: f64, floor_z: f64) -> Vec<Mount> {
        let config = self.config;
        let is_tray = config.architecture.is_tray();
        let is_gasket = config.architecture.is_gasket();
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

    pub fn attach_module_case_geometry(&mut self, modules: Vec<crate::model::ResolvedModule>) {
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
                push_subtract_prism(
                    &mut body.body,
                    &format!("module-opening:{idx}"),
                    ExactRing::from_polygon(&opening.geometry.points),
                    opening.geometry.z,
                    opening.geometry.z + opening.geometry.height,
                    Some(FeatureSemantic::PortCutout),
                );
            }
        }
        self.result.modules = modules;
    }
}

fn mounts_geometry_valid(config: &MechanicalConfiguration) -> bool {
    super::rules::all_active_mounts(config).all(|m| {
        m.at.x.is_finite()
            && m.at.y.is_finite()
            && m.hole_diameter.is_finite()
            && m.hole_diameter > 0.0
    })
}

/// Resolver-free check matching the early-return guards of
/// [`MechanicalResolver::validate_base_inputs`] for read-time previews.
pub(crate) fn valid_base_board<'a>(
    document: &'a ProjectDoc,
    config: &MechanicalConfiguration,
    contours: &[Contour],
) -> Option<&'a Board> {
    let ok = document
        .mechanical
        .as_ref()
        .is_none_or(dimensions_are_valid)
        && dimensions_are_valid(config)
        && contours
            .iter()
            .all(|c| crate::case::valid_opening_polygon(&c.points))
        && mounts_geometry_valid(config);
    ok.then(|| document.boards.iter().find(|b| b.id == config.board_id))
        .flatten()
}

/// Folds module and hardware occupancy into
/// `component_volumes`/`profile_openings`/`keepouts` and returns the module
/// floor, recording diagnostics through `diagnostics`/`generation_blocked`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn collect_module_and_hardware_inner(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    board: &Board,
    module_resolution: &crate::model::ModuleResolution,
    component_volumes: &mut Vec<(String, CaseOpening)>,
    component_volume_purposes: &mut Vec<ObstaclePurpose>,
    profile_openings: &mut Vec<CaseOpening>,
    keepouts: &mut KeepoutMap,
    diagnostics: &mut Vec<Finding>,
    generation_blocked: &mut bool,
) -> f64 {
    for finding in crate::modules::embedded_findings(document, &config.board_id)
        .iter()
        .filter(|finding| finding.scope == Scope::Case)
    {
        super::types::push_finding(
            diagnostics,
            generation_blocked,
            &finding.id,
            finding.severity.clone(),
            &finding.message,
            finding.target_ids.clone(),
        );
    }
    for part in document
        .parts
        .iter()
        .filter(|part| board.part_ids.contains(&part.id))
    {
        if let Some(definition) = document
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
                super::types::push_finding(
                    diagnostics,
                    generation_blocked,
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
        super::types::push_finding(
            diagnostics,
            generation_blocked,
            &finding.id,
            finding.severity.clone(),
            &finding.message,
            finding.target_ids.clone(),
        );
    }
    for module in &module_resolution.modules {
        let Some(instance) = document.modules.iter().find(|m| m.id == module.id) else {
            continue;
        };
        let travel = match config.architecture.gasket_compression() {
            Some(compression) if instance.attachment == ModuleAttachment::Board => {
                compression.downward_travel_mm
            }
            _ => 0.0,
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
                config,
            );
        }
        for (volume, purpose) in module
            .board
            .iter()
            .map(|geometry| (geometry, ObstaclePurpose::Protected))
            .chain(module.volumes.iter().map(|v| {
                let purpose = if v.qualified {
                    ObstaclePurpose::Protected
                } else {
                    ObstaclePurpose::Unknown(UnknownObstacleReason::UnverifiedAccess)
                };
                (&v.geometry, purpose)
            }))
        {
            let mut swept = volume.clone();
            swept.z -= travel + instance.service_clearance;
            swept.height += 2.0 * (travel + instance.service_clearance);
            module_floor = module_floor.min(swept.z);
            component_volumes.push((module.id.clone(), swept));
            component_volume_purposes.push(purpose);
        }
        profile_openings.extend(module.openings.iter().map(|v| v.geometry.clone()));
        if module
            .volumes
            .iter()
            .chain(&module.openings)
            .any(|v| !v.qualified)
        {
            super::types::push_finding(
                diagnostics,
                generation_blocked,
                &format!("module/{}/unqualified-volume", module.id),
                Severity::Error,
                "Module occupancy or access geometry requires qualification before exact case output.",
                vec![module.id.clone()],
            );
        }
    }
    module_floor
}
