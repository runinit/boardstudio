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
mod part_geometry;
mod placement;
mod ports;
pub use ports::{auto_port_candidates, part_mounting_candidates};
mod stack;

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

fn switch_mounting_datum(family: MechanicalSwitchFamily) -> f64 {
    match family {
        MechanicalSwitchFamily::ChocV1 => 3.5,
        MechanicalSwitchFamily::GateronLowProfile => 4.0,
        MechanicalSwitchFamily::Mx | MechanicalSwitchFamily::ChocV2 => 5.0,
    }
}

fn inferred_switch_family(
    part: &Part,
    definition: &PartDefinition,
) -> Option<MechanicalSwitchFamily> {
    generator_switch_family(definition, part.generator_parameters.as_ref())
}

/// The switch family a definition's generator implies; a part's own generator parameters
/// replace the definition's for the same key. A definition seen without a part passes `None`.
pub fn generator_switch_family(
    definition: &PartDefinition,
    part_parameters: Option<&std::collections::BTreeMap<String, serde_json::Value>>,
) -> Option<MechanicalSwitchFamily> {
    let source = definition
        .generator
        .as_ref()
        .map(|generator| generator.source.to_ascii_lowercase())
        .unwrap_or_default();
    match source.as_str() {
        "ceoloide/switch_mx" => Some(MechanicalSwitchFamily::Mx),
        "ceoloide/switch_gateron_ks27_ks33" => Some(MechanicalSwitchFamily::GateronLowProfile),
        source if source.ends_with("/switch_choc_v1_v2") => {
            let (v1, v2) = choc_support(definition, part_parameters);
            match (v1, v2) {
                (true, _) => Some(MechanicalSwitchFamily::ChocV1),
                (false, true) => Some(MechanicalSwitchFamily::ChocV2),
                _ => None,
            }
        }
        _ => None,
    }
}

fn choc_support(
    definition: &PartDefinition,
    part_parameters: Option<&std::collections::BTreeMap<String, serde_json::Value>>,
) -> (bool, bool) {
    (
        definition.generator_flag(part_parameters, "choc_v1_support", true),
        definition.generator_flag(part_parameters, "choc_v2_support", true),
    )
}

fn supports_both_choc_versions(part: &Part, definition: &PartDefinition) -> bool {
    definition.generator.as_ref().is_some_and(|generator| {
        generator
            .source
            .to_ascii_lowercase()
            .ends_with("/switch_choc_v1_v2")
            && choc_support(definition, part.generator_parameters.as_ref()) == (true, true)
    })
}

/// The family on the profile assigned to the part's definition.
fn assigned_family(
    config: &MechanicalConfiguration,
    part: &Part,
) -> Option<MechanicalSwitchFamily> {
    config
        .profiles
        .iter()
        .find(|profile| profile.definition_id == part.definition_id)
        .and_then(|profile| profile.switch_family)
}

/// The assigned family, else the one the definition's generator implies.
fn effective_family(
    config: &MechanicalConfiguration,
    part: &Part,
    definition: &PartDefinition,
) -> Option<MechanicalSwitchFamily> {
    assigned_family(config, part).or_else(|| inferred_switch_family(part, definition))
}

/// Earlier saved catalogue profiles stored the MX mounting datum as a gap. Recognize only the
/// exact reviewed sources and original value; custom profiles and user-specified engagement
/// distances retain their meaning.
fn is_legacy_mx_stabilizer(profile: &MechanicalPartProfile) -> bool {
    profile.plate_to_pcb == 5.0
        && profile.source_geometry.as_ref().is_some_and(|source| {
            source.text == include_str!("../../../tests/fixtures/mechanical/STAB_MX_2u.kicad_mod")
                || source.text
                    == include_str!("../../../tests/fixtures/mechanical/STAB_MX_6.25u.kicad_mod")
        })
}

fn is_switch_position(part: &Part, definition: &PartDefinition) -> bool {
    rules::is_switch_definition(definition, part.generator_parameters.as_ref())
}

pub fn default_material(part_id: &str, method: &PlateMethod) -> &'static str {
    if part_id.ends_with("foam") {
        return "EVA";
    }
    match method {
        PlateMethod::Printed => "PLA",
        PlateMethod::Cnc => "Aluminium",
        PlateMethod::CutSheet => "Acrylic",
        PlateMethod::PcbFr4 => "FR-4",
    }
}

pub fn default_layer_process(
    part_id: &str,
    method: PlateMethod,
    thickness: f64,
) -> MechanicalPartProcess {
    let method = if part_id.ends_with("foam") {
        PlateMethod::CutSheet
    } else {
        method
    };
    MechanicalPartProcess {
        part_id: part_id.into(),
        material: default_material(part_id, &method).into(),
        method,
        thickness,
        profile: None,
        constraints_version: dfm::LEGACY_VERSION.into(),
    }
}

/// The plate-to-PCB mounting datum baseline for a switch family.
pub fn mounting_datum(family: MechanicalSwitchFamily) -> f64 {
    switch_mounting_datum(family)
}

/// The default plate thickness for a switch family.
pub fn default_plate_thickness(family: MechanicalSwitchFamily) -> f64 {
    match family {
        MechanicalSwitchFamily::ChocV1 => 1.3,
        MechanicalSwitchFamily::GateronLowProfile => 1.2,
        MechanicalSwitchFamily::Mx | MechanicalSwitchFamily::ChocV2 => 1.5,
    }
}

/// The default plate-foam thickness for a plate-to-PCB gap.
pub fn default_plate_foam_thickness(gap: f64) -> f64 {
    (((gap - 0.2).min(3.0) + 0.000001) * 10.0).floor().max(0.0) / 10.0
}

/// The default PCB-to-case bottom-foam thickness for new configurations.
/// Acoustic foam layers are optional but on by default; `0.0` omits the layer.
pub const DEFAULT_BOTTOM_FOAM_THICKNESS: f64 = 1.5;

/// The default gasket layout used when gasket mounting is first selected.
pub fn default_gasket_layout() -> MechanicalGasketLayout {
    MechanicalGasketLayout {
        auto_size: Some(true),
        adhesive_thickness: None,
        minimum_foam_thickness: None,
        preset_id: None,
        material: None,
        length: 80.0,
        width: 3.0,
        thickness: 2.0,
        compression: 0.15,
        supports: Vec::new(),
    }
}

/// The default internal gasket (internal closure) configuration.
pub fn default_internal_gasket() -> InternalGasketConfiguration {
    InternalGasketConfiguration {
        version: GasketConstructionVersion::InternalV1,
        minimum_wall: 2.0,
        support_clearance: None,
        tolerance: 0.05,
        support_count: 4,
        auto_count: Some(true),
        hardware: InternalClosureHardware {
            id: "custom-m2".into(),
            thread: "M2 × 0.4".into(),
            screw_lengths: vec![8.0, 10.0, 12.0, 14.0, 15.0, 16.0],
            thread_diameter: 2.0,
            pitch: 0.4,
            drive: ScrewDrive::Hex,
            installation: InsertInstallation::HeatSet,
            length_datum: ScrewLengthDatum::UnderHead,
            head_profile: ScrewHeadProfile::Flat,
            fixed_length: None,
            head_diameter: 4.0,
            head_height: 1.0,
            hole_diameter: 2.2,
            insert_diameter: 3.2,
            insert_length: 3.0,
            seat_diameter: 2.8,
            seat_depth: 3.5,
            engagement: 2.5,
            thread_start: 0.2,
            tip_allowance: 0.1,
            bottoming_clearance: 0.5,
            roof: 1.5,
            surround: 1.5,
            seat_lead_depth: 0.25,
            seat_lead_diameter: 3.0,
            bearing_thickness: 1.5,
        },
    }
}

fn material_is_valid(part_id: &str, method: &PlateMethod, material: &str) -> bool {
    if part_id.ends_with("foam") || *method == PlateMethod::CutSheet {
        return material == default_material(part_id, method);
    }
    ManufacturingProcessProfile::from_material(method, material).is_some()
}

fn normalize_process_profile(process: &mut MechanicalPartProcess) {
    if process.profile.is_some() || process.constraints_version == dfm::JLC_VERSION {
        process.profile =
            ManufacturingProcessProfile::from_material(&process.method, &process.material);
        if process.constraints_version.is_empty()
            || process.constraints_version == dfm::LEGACY_VERSION
            || process.constraints_version == dfm::JLC_VERSION
        {
            process.constraints_version = if process.profile.is_some() {
                dfm::JLC_VERSION
            } else {
                dfm::LEGACY_VERSION
            }
            .into();
        }
    } else if process.constraints_version.trim().is_empty() {
        process.constraints_version = dfm::LEGACY_VERSION.into();
    }
}

fn normalized_processes(config: &MechanicalConfiguration) -> Vec<MechanicalPartProcess> {
    let mut processes = config.part_processes.clone().unwrap_or_default();
    for (part_id, thickness) in [
        ("plate", config.plate_thickness),
        ("plate-foam", config.plate_foam_thickness),
        ("bottom-foam", config.bottom_foam_thickness),
        ("bottom", config.bottom_thickness),
    ] {
        if !processes.iter().any(|process| process.part_id == part_id) {
            processes.push(default_layer_process(
                part_id,
                config.method.clone(),
                thickness,
            ));
        }
    }
    for process in &mut processes {
        if process.part_id.ends_with("foam") {
            process.method = PlateMethod::CutSheet;
        } else if process.part_id == "plate" {
            process.method = config.method.clone();
        }
        if !material_is_valid(&process.part_id, &process.method, &process.material) {
            process.material = default_material(&process.part_id, &process.method).into();
        }
        normalize_process_profile(process);
        let stack_thickness = match process.part_id.as_str() {
            "plate" => Some(config.plate_thickness),
            "plate-foam" => Some(config.plate_foam_thickness),
            "bottom-foam" => Some(config.bottom_foam_thickness),
            "bottom" => Some(config.bottom_thickness),
            _ => None,
        };
        if let Some(thickness) = stack_thickness {
            process.thickness = thickness;
        } else if process.thickness < 0.0 {
            process.thickness = 1.0;
        }
    }
    processes
}

fn transform_part_points(part: &Part, points: &[Vec2]) -> Vec<Vec2> {
    points
        .iter()
        .map(|point| crate::geometry::part_to_world(*point, &part.pose, part.side.clone()))
        .collect()
}

pub(crate) fn plate_case_ir(
    revision: u64,
    id: impl Into<String>,
    name: impl Into<String>,
    board_id: impl Into<String>,
    z: Option<f64>,
    thickness: f64,
    contours: Vec<Contour>,
) -> CaseIR {
    CaseIR {
        revision,
        contours,
        body: CaseBody {
            features: None,
            openings: None,
            id: id.into(),
            name: name.into(),
            board_id: board_id.into(),
            kind: CaseKind::Plate,
            thickness,
            clearance: 0.0,
            material_id: None,
            z,
            wall_height: None,
            wall_thickness: None,
            mounts: None,
            cavity_corner_radius: None,
            pcb_source: None,
            gasket: None,
            ..CaseBody::default()
        },
    }
}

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
        (pcb_bottom, battery_z, floor_z): (f64, f64, f64),
    ) {
        let config = self.config;
        let battery_envelope = config
            .battery
            .as_ref()
            .map(|battery| part_geometry::battery_keepout(battery, config.clearance));
        for (part_id, volume) in component_volumes {
            if volume.z < floor_z - 1e-7 {
                self.issue(
                    &format!("component-floor:{part_id}"),
                    Severity::Error,
                    "Component clearance envelope extends below the case floor.",
                    vec![part_id.clone(), "bottom".into()],
                );
            }
            if volume.z < pcb_bottom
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
                if !body.body.ops.is_empty() {
                    let op_id = format!("module-opening:{idx}:{}", body.body.ops.len());
                    body.body.ops.push(BodyOp::SubtractPrism {
                        id: op_id,
                        ring: ExactRing::from_polygon(&opening.geometry.points),
                        z_min: opening.geometry.z,
                        z_max: opening.geometry.z + opening.geometry.height,
                        semantic: Some(FeatureSemantic::PortCutout),
                    });
                } else {
                    let list = body.body.openings.get_or_insert_with(Vec::new);
                    if !list.contains(&opening.geometry) {
                        list.push(opening.geometry.clone());
                    }
                }
            }
        }
        self.result.modules = modules;
    }
}

pub(crate) fn propose_mounts(config: &MechanicalConfiguration, contours: &[Contour]) -> Vec<Mount> {
    placement::MountSearch {
        material: contours,
        pcb: None,
        keepouts: &KeepoutMap::from_configuration(config),
        clearance: config.clearance,
        rim_margin: config.clearance.max(0.2),
        upper_clearance: None,
    }
    .mounts(
        3.,
        3.,
        placement::target_count(contours),
        placement::MOUNT_PROPOSAL_PREFIX,
    )
}

fn empty_assembly(revision: u64, contours: &[Contour]) -> MechanicalAssembly {
    MechanicalAssembly {
        finding_markers: vec![],
        modules: vec![],
        generated_materials: vec![],
        gasket_supports: vec![],
        gasket_tracks: vec![],
        generated_hardware: vec![],
        pcb_reference: None,
        suggested_mounts: vec![],
        suggested_suspension_mounts: vec![],
        nominal_plate_contours: vec![],
        revision,
        plate_contours: contours.to_vec(),
        case: CaseAssemblyIR {
            revision,
            bodies: vec![],
        },
        stack: vec![],
        part_descriptors: vec![],
        dfm_quick_fixes: vec![],
        pcb_mount_requirements: vec![],
        diagnostics: vec![],
        generation_blocked: false,
    }
}

struct PlacementGeometry {
    keepouts: KeepoutMap,
    part_geometry: PartGeometry,
    part_volume_count: usize,
    modules: ModuleResolution,
    auto_openings: Vec<ports::AutoPort>,
    floor_z: f64,
}

/// Read-time settings use the same fixed interfaces as construction. This stops
/// after ports and battery placement, before resolving any pair-linked gaskets.
fn preview_automatic_battery(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    contours: &[Contour],
) -> Option<MechanicalBattery> {
    if contours.is_empty() {
        return None;
    }
    let stage = resolve_profiles(document, config);
    let (config, incompatible_switches) = stage.as_ref().map_or((config, Vec::new()), |stage| {
        (&stage.config, stage.incompatible_switches.clone())
    });
    let mut resolver = MechanicalResolver {
        document,
        config,
        result: empty_assembly(document.revision, contours),
    };
    let frame = resolver.resolve_frame_contours(contours);
    let board = resolver.validate_base_inputs(contours, incompatible_switches)?;
    let geometry = resolver.prepare_placement(board, contours, &frame);
    placement::battery(config, contours, &geometry.keepouts)
}

fn gasket_board_outline(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    board: &Board,
) -> Result<Option<crate::geometry::ResolvedBoardOutline>, String> {
    let tabbed = document.definitions.iter().any(|definition| {
        (!definition.mounting_tabs.is_empty()
            || definition
                .generator
                .as_ref()
                .is_some_and(|g| g.source == "boardstudio/gasket_tab"))
            && document.parts.iter().any(|part| {
                part.definition_id == definition.id
                    && board.part_ids.contains(&part.id)
                    && !part.is_visual_only()
            })
    });
    let pcb_features = tabbed
        || document
            .flex_slots
            .get(&board.id)
            .is_some_and(|slots| !slots.is_empty());
    let pcb_carrier = matches!(
        config.architecture,
        Some(EnclosureArchitecture::Gasket {
            carrier: GasketCarrier::Pcb,
            ..
        })
    );
    if !pcb_features && !pcb_carrier {
        return Ok(None);
    }

    let flipped = document.physical_instance_id.as_ref().is_some_and(|id| {
        document
            .hardware
            .iter()
            .flat_map(|hardware| &hardware.instances)
            .any(|instance| &instance.id == id && instance.flipped)
    });
    // The outline sources remain canonical in effective documents while the
    // physical half's parts have already been reflected.
    let canonical;
    let source = if flipped {
        canonical = {
            let mut copy = document.clone();
            inputs::mirror_document_parts(&mut copy, document, &board.id);
            copy
        };
        &canonical
    } else {
        document
    };
    let (cache, _, _) = crate::geometry::outlines(source, None, &[]);
    let mut outline = match crate::geometry::resolve_board_outline(source, &cache, &board.id) {
        Ok(outline) if !outline.board_contours.is_empty() => outline,
        Ok(_) | Err(_) if !pcb_features => return Ok(None),
        Ok(_) => return Err("PCB tabs and flex slots need a resolved base board outline.".into()),
        Err(message) => return Err(message),
    };
    let authored_tabs =
        boardstudio_core_kernel::outline_versions::active_version(source, &board.id)
            .is_some_and(|version| version.ownership.is_fixed())
            && outline.resolved_mounting_tabs.iter().any(|tab| {
                tab.contact_pads.iter().any(|pad| {
                    crate::geometry2d::polygon_within_contours(
                        &pad.points,
                        &outline.base_board_contours,
                    )
                })
            });
    if flipped {
        outline.board_contours = inputs::mirror_contours(outline.board_contours);
        outline.base_board_contours = inputs::mirror_contours(outline.base_board_contours);
    }
    if authored_tabs || (pcb_features && outline.base_board_contours == outline.board_contours) {
        // Fixed fabrication geometry can already contain the ears and slots.
        // Use a part envelope that excludes PCB tab providers in that case.
        outline.base_board_contours = inputs::fallback_case_contours(document, &board.id);
        if outline.base_board_contours.is_empty()
            && !matches!(
                config.architecture,
                Some(EnclosureArchitecture::Gasket {
                    plate_mode: PlateMode::Plateless,
                    ..
                })
            )
        {
            return Err("The switch plate needs a base board outline or part envelope independent of PCB tabs and flex slots.".into());
        }
    }
    Ok(Some(outline))
}

pub fn resolve(document: &ProjectDoc, contours: &[Contour]) -> MechanicalAssembly {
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
        return result;
    };
    let profile_stage = resolve_profiles(document, config);
    let (mut effective_config, incompatible_switches) = profile_stage
        .map(|stage| (stage.config, stage.incompatible_switches))
        .unwrap_or_else(|| (config.clone(), Vec::new()));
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
                .map(|board| gasket_board_outline(document, resolver.config, board))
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
        return resolver.result;
    };
    let outline = match early_gbo {
        Some(result) => match result {
            Ok(outline) => outline,
            Err(message) => {
                resolver.issue(
                    "plate-base-outline",
                    Severity::Error,
                    &message,
                    vec![board.id.clone()],
                );
                return resolver.result;
            }
        },
        None => match gasket_board_outline(document, resolver.config, board) {
            Ok(outline) => outline,
            Err(message) => {
                resolver.issue(
                    "plate-base-outline",
                    Severity::Error,
                    &message,
                    vec![board.id.clone()],
                );
                return resolver.result;
            }
        },
    };
    let (contours, base_board_contours) = outline.as_ref().map_or((contours, None), |outline| {
        let base = &outline.base_board_contours;
        (
            outline.board_contours.as_slice(),
            (!base.is_empty()).then_some(base),
        )
    });
    if outline.is_some() {
        frame_contours = resolver.resolve_frame_contours(contours);
    }
    let gasket = compilers::is_gasket_architecture(resolver.config);
    let sheet = construction::uses_sheet_bottom(resolver.config);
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
        resolver.result.plate_contours = base.clone();
    }
    let base_diagnostics = resolver.result.diagnostics.clone();
    let mut placement = resolver.prepare_placement(board, contours, &frame_contours);
    let precision_plate_mount = matches!(
        resolver.config.architecture,
        Some(EnclosureArchitecture::TopMount { .. } | EnclosureArchitecture::BottomMount { .. })
    );
    let mut floor_z = placement.floor_z;
    // Note: keep auto bezel expansion before finalizing battery/closures if closure bezel needs space.
    if !gasket
        && !sheet
        && !monolithic_tray
        && !precision_plate_mount
        && resolver.config.closure_mounts.is_none()
    {
        let switches = placement
            .keepouts
            .entries()
            .iter()
            .filter(|entry| entry.kind == KeepoutKind::SwitchHousing)
            .count();
        let initial = placement::closures(
            resolver.config,
            contours,
            &resolver.result.plate_contours,
            &placement.keepouts,
            resolver.config.plate_to_pcb - floor_z,
        );
        if switches >= 1
            && initial.len() < placement::target_count(contours)
            && frame_dimensions_are_valid(resolver.config)
        {
            // Expand only the case bezel outward so closure bosses can sit outside a snug PCB
            // without slicing into PCB corners.
            let closure_boss_r = 2.7 / 2.0 + placement::radial_wall(resolver.config);
            let extra = 2.0 * closure_boss_r + resolver.config.clearance.max(0.2) + 0.6;
            // The speculative probe below resets the plate outline; keep the
            // resolved plate (with switch cutouts) so a rejected expansion
            // leaves no side effects.
            let pre_probe_plate = resolver.result.plate_contours.clone();
            let expanded_frame = resolver.resolve_frame_contours_with_offset(contours, extra);
            // A recessed tray keeps its captive PCB-outline plate even when the
            // bezel grows; every other architecture plates the expanded frame.
            let expanded_plate = if let Some(base) = base_board_contours {
                base.clone()
            } else if compilers::is_monolithic_tray(resolver.config) {
                contours.to_vec()
            } else {
                expanded_frame.clone()
            };
            let mut expanded_resolver = MechanicalResolver {
                document,
                config: resolver.config,
                result: MechanicalAssembly {
                    diagnostics: base_diagnostics,
                    plate_contours: expanded_plate,
                    ..empty_assembly(document.revision, contours)
                },
            };
            let expanded_placement =
                expanded_resolver.prepare_placement(board, contours, &expanded_frame);
            let expanded_closures = placement::closures(
                expanded_resolver.config,
                contours,
                &expanded_resolver.result.plate_contours,
                &expanded_placement.keepouts,
                expanded_resolver.config.plate_to_pcb - expanded_placement.floor_z,
            );
            if expanded_closures.len() > initial.len() {
                frame_contours = expanded_frame;
                placement = expanded_placement;
                floor_z = placement.floor_z;
                resolver.result = expanded_resolver.result;
            } else {
                resolver.result.plate_contours = pre_probe_plate;
            }
        }
    }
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
    if effective_config.battery.is_none() && inputs::wants_wireless_battery(document) {
        effective_config.battery = placement::battery(&effective_config, contours, &keepouts);
        if let Some(battery) = &effective_config.battery {
            keepouts.add_battery(battery, effective_config.clearance);
        } else {
            result
                .diagnostics
                .push(inputs::battery_omitted_finding(&effective_config.board_id));
        }
    }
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
        return resolver.result;
    };
    let occupied_floor_z = component_volumes
        .iter()
        .map(|(_, volume)| volume.z)
        .fold(-resolver.config.pcb_thickness, f64::min);
    let datums = datums::EnclosureDatums::solve_with_occupied(
        resolver.config,
        floor_z,
        occupied_floor_z,
        battery_height,
    );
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
    let gasket = compilers::is_gasket_architecture(resolver.config);
    let sheet = construction::uses_sheet_bottom(resolver.config);
    let monolithic_tray = compilers::is_monolithic_tray(resolver.config);
    let precision_plate_mount = matches!(
        resolver.config.architecture,
        Some(EnclosureArchitecture::TopMount { .. } | EnclosureArchitecture::BottomMount { .. })
    );
    if !gasket && !monolithic_tray && !precision_plate_mount {
        resolver.result.suggested_mounts = placement::closures(
            resolver.config,
            contours,
            &resolver.result.plate_contours,
            &keepouts,
            resolver.config.plate_to_pcb - datums.floor_z,
        );
        if resolver.config.closure_mounts.is_none() && !sheet {
            let switches = keepouts
                .entries()
                .iter()
                .filter(|entry| entry.kind == KeepoutKind::SwitchHousing)
                .count();
            if switches > 1 && resolver.result.suggested_mounts.len() < 4 {
                resolver.issue(
                    "closure-count",
                    Severity::Warning,
                    "Fewer than four clear closure locations fit on this board.",
                    vec![],
                );
            }
        }
    }
    let mut result = resolver.result;
    if effective_config.closure_mounts.is_none()
        && !gasket
        && !sheet
        && !monolithic_tray
        && !precision_plate_mount
    {
        for mount in &result.suggested_mounts {
            keepouts.add_mount(mount);
        }
        effective_config.closure_mounts = Some(result.suggested_mounts.clone());
    }
    if document.mechanical_auto
        && matches!(
            effective_config.mount,
            MechanicalMount::Tray | MechanicalMount::Rigid
        )
        && !sheet
        && !effective_config.integrated_plate_frame
        && !precision_plate_mount
        && effective_config.mounts.is_empty()
        && keepouts
            .entries()
            .iter()
            .any(|entry| entry.kind == KeepoutKind::SwitchHousing)
    {
        if effective_config.mount == MechanicalMount::Tray {
            effective_config.mounts =
                placement::tray_suspension_mounts(&effective_config, contours, &keepouts);
        } else {
            let hole = 2.2;
            let search = placement::MountSearch {
                material: contours,
                pcb: None,
                keepouts: &keepouts,
                clearance: effective_config.clearance,
                rim_margin: effective_config.clearance.max(0.2),
                upper_clearance: None,
            };
            effective_config.mounts = search.mounts(
                hole,
                hole / 2.0 + placement::radial_wall(&effective_config),
                placement::target_count(contours).min(4),
                placement::AUTO_SUSPENSION_PREFIX,
            );
        }
        for mount in &mut effective_config.mounts {
            mount.kind = MountKind::Boss;
            mount.height = Some(if effective_config.mount == MechanicalMount::Tray {
                datums.pcb_bottom - datums.floor_z
            } else {
                effective_config.plate_to_pcb - datums.floor_z
            });
        }
        result
            .suggested_suspension_mounts
            .clone_from(&effective_config.mounts);
    }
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
        (datums.pcb_bottom, datums.battery_z, datums.floor_z),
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
    construction::finalize_assembly(
        &mut resolver,
        contours,
        &compiled_joints.pcb_requirements,
        &component_volumes[..part_volume_count],
    );
    // Publish the compiled plate after the nominal mount checks, which also
    // validate shell closure sites outside the clipped switch plate.
    resolver.finalize_plate(&component_volumes);
    resolver.result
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
        let pos = cache.iter().position(
            |(cached_hash, (cached_contours, cached_bits), _)| {
                *cached_hash == hash
                    && *cached_bits == amount_bits
                    && cached_contours.as_slice() == contours
            },
        )?;
        let entry = cache.remove(pos)?;
        let result = entry.2.clone();
        cache.push_back(entry);
        Some(result)
    }) {
        return hit;
    }

    let mut body_ir = plate_case_ir(
        revision,
        "mechanical-frame-outline",
        "Frame outline",
        "",
        None,
        1.0,
        contours.iter().filter(|c| !c.hole).cloned().collect(),
    );
    body_ir.body.clearance = amount;
    let ir = CaseAssemblyIR {
        revision,
        bodies: vec![body_ir],
    };
    let result = crate::case::prepare(&ir).map(|prepared| {
        let mut expanded: Vec<Contour> = prepared.bodies[0]
            .regions
            .iter()
            .map(|region| Contour {
                points: region.outer.clone(),
                hole: false,
            })
            .collect();
        expanded.extend(contours.iter().filter(|c| c.hole).cloned());
        expanded
    });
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
