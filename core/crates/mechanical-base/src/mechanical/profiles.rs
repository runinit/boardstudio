//! Part profiles, switch families, process defaults, and assembly constructors.
use super::rules;
use crate::model::*;

pub fn switch_mounting_datum(family: MechanicalSwitchFamily) -> f64 {
    match family {
        MechanicalSwitchFamily::ChocV1 => 3.5,
        MechanicalSwitchFamily::GateronLowProfile => 4.0,
        MechanicalSwitchFamily::Mx | MechanicalSwitchFamily::ChocV2 => 5.0,
    }
}

pub fn inferred_switch_family(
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

pub fn choc_support(
    definition: &PartDefinition,
    part_parameters: Option<&std::collections::BTreeMap<String, serde_json::Value>>,
) -> (bool, bool) {
    (
        definition.generator_flag(part_parameters, "choc_v1_support", true),
        definition.generator_flag(part_parameters, "choc_v2_support", true),
    )
}

pub fn supports_both_choc_versions(part: &Part, definition: &PartDefinition) -> bool {
    definition.generator.as_ref().is_some_and(|generator| {
        generator
            .source
            .to_ascii_lowercase()
            .ends_with("/switch_choc_v1_v2")
            && choc_support(definition, part.generator_parameters.as_ref()) == (true, true)
    })
}

/// The family on the profile assigned to the part's definition.
pub fn assigned_family(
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
pub fn effective_family(
    config: &MechanicalConfiguration,
    part: &Part,
    definition: &PartDefinition,
) -> Option<MechanicalSwitchFamily> {
    assigned_family(config, part).or_else(|| inferred_switch_family(part, definition))
}

/// Earlier saved catalogue profiles stored the MX mounting datum as a gap. Recognize only the
/// exact reviewed sources and original value; custom profiles and user-specified engagement
/// distances retain their meaning.
pub fn is_legacy_mx_stabilizer(profile: &MechanicalPartProfile) -> bool {
    profile.plate_to_pcb == 5.0
        && profile.source_geometry.as_ref().is_some_and(|source| {
            source.text
                == include_str!("../../../../tests/fixtures/mechanical/STAB_MX_2u.kicad_mod")
                || source.text
                    == include_str!("../../../../tests/fixtures/mechanical/STAB_MX_6.25u.kicad_mod")
        })
}

pub fn is_switch_position(part: &Part, definition: &PartDefinition) -> bool {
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
        thickness: Some(thickness),
        profile: None,
        constraints_version: rules::LEGACY_DFM_VERSION.into(),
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

pub fn material_is_valid(part_id: &str, method: &PlateMethod, material: &str) -> bool {
    if part_id.ends_with("foam") || *method == PlateMethod::CutSheet {
        return material == default_material(part_id, method);
    }
    ManufacturingProcessProfile::from_material(method, material).is_some()
}

pub fn normalize_process_profile(process: &mut MechanicalPartProcess) {
    if process.profile.is_some() || process.constraints_version == rules::JLC_DFM_VERSION {
        process.profile =
            ManufacturingProcessProfile::from_material(&process.method, &process.material);
        if process.constraints_version.is_empty()
            || process.constraints_version == rules::LEGACY_DFM_VERSION
            || process.constraints_version == rules::JLC_DFM_VERSION
        {
            process.constraints_version = if process.profile.is_some() {
                rules::JLC_DFM_VERSION
            } else {
                rules::LEGACY_DFM_VERSION
            }
            .into();
        }
    } else if process.constraints_version.trim().is_empty() {
        process.constraints_version = rules::LEGACY_DFM_VERSION.into();
    }
}

pub fn normalized_processes(config: &MechanicalConfiguration) -> Vec<MechanicalPartProcess> {
    let mut processes = config.part_processes.clone().unwrap_or_default();
    // Read-time view only: stack layers always appear, synthesized from the
    // stack scalars when no explicit override is stored. The persisted
    // `part_processes` stays sparse and is never written back here.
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
        if stack_thickness.is_some() {
            process.thickness = stack_thickness;
        } else if process.thickness.is_none_or(|thickness| thickness < 0.0) {
            process.thickness = Some(1.0);
        }
    }
    processes
}

pub fn transform_part_points(part: &Part, points: &[Vec2]) -> Vec<Vec2> {
    points
        .iter()
        .map(|point| crate::geometry::part_to_world(*point, &part.pose, part.side.clone()))
        .collect()
}

pub fn plate_case_ir(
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

pub fn empty_assembly(revision: u64, contours: &[Contour]) -> MechanicalAssembly {
    MechanicalAssembly {
        finding_markers: vec![],
        modules: vec![],
        generated_materials: vec![],
        gasket_supports: vec![],
        gasket_tracks: vec![],
        closure_sites: vec![],
        magnetic_rails: vec![],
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
        battery: None,
        battery_pose: None,
        diagnostics: vec![],
        generation_blocked: false,
    }
}

/// Reference defaults for a board that has no stored configuration.
///
/// Ports the adapter's `case_settings::initial_settings` family selection, plate
/// and foam derivation, board thickness and standard process overrides onto the
/// Core-owned default helpers.
pub fn default_configuration(
    document: &ProjectDoc,
    board_id: &str,
) -> Result<MechanicalConfiguration, String> {
    let board = document
        .boards
        .iter()
        .find(|board| board.id == board_id)
        .ok_or("Board is unavailable")?;
    let mut candidates = document
        .parts
        .iter()
        .filter(|part| board.part_ids.contains(&part.id))
        .filter_map(|part| {
            let definition = document
                .definitions
                .iter()
                .find(|definition| definition.id == part.definition_id)?;
            if !is_switch_position(part, definition) {
                return None;
            }
            definition
                .mechanical_profile
                .as_ref()
                .and_then(|profile| profile.switch_family)
                .or_else(|| inferred_switch_family(part, definition))
        });
    let family = candidates
        .next()
        .filter(|first| candidates.all(|f| mounting_datum(f) == mounting_datum(*first)))
        .unwrap_or(MechanicalSwitchFamily::Mx);
    let plate_thickness = default_plate_thickness(family);
    let plate_to_pcb = mounting_datum(family) - plate_thickness;
    let plate_foam_thickness = default_plate_foam_thickness(plate_to_pcb);
    let pcb_thickness = if board.thickness.is_finite() && board.thickness > 0.0 {
        board.thickness
    } else {
        1.6
    };
    let bottom_foam_thickness = DEFAULT_BOTTOM_FOAM_THICKNESS;
    let bottom_thickness = 3.0;
    let method = PlateMethod::Printed;
    let mut part_processes = vec![
        default_layer_process("plate", method.clone(), plate_thickness),
        default_layer_process("plate-foam", PlateMethod::CutSheet, plate_foam_thickness),
        default_layer_process("bottom-foam", PlateMethod::CutSheet, bottom_foam_thickness),
        default_layer_process("bottom", method.clone(), bottom_thickness),
    ];
    for process in &mut part_processes {
        if process.method == PlateMethod::Printed {
            process.profile = Some(ManufacturingProcessProfile::Jlc3dpFdm);
            normalize_process_profile(process);
        }
    }
    Ok(MechanicalConfiguration {
        hardware: None,
        critical_fits: None,
        openings: None,
        disabled_auto_ports: Vec::new(),
        opening_allowance: None,
        stabilizers: None,
        part_processes: Some(part_processes),
        gasket_supports: Vec::new(),
        closure_mounts: None,
        pinned_closure_mount_ids: None,
        magnetic_rails: None,
        board_id: board_id.to_string(),
        next_opening_identity: 0,
        next_critical_fit_identity: 0,
        next_hardware_identity: 0,
        next_mount_identity: 0,
        battery: None,
        mounts: Vec::new(),
        method,
        architecture: EnclosureArchitecture::default(),
        attachments: ModularAttachments::default(),
        exterior_profile: ExteriorProfileSpec::default(),
        plate_thickness,
        plate_foam_thickness,
        pcb_thickness,
        bottom_foam_thickness,
        bottom_thickness,
        plate_to_pcb,
        wall_thickness: 2.0,
        clearance: 0.4,
        profiles: Vec::new(),
    })
}
