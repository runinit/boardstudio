//! Pure projections from the accepted document and resolved assembly into the rows the Case
//! mechanical inspector renders, so the field tables stay declarative and natively testable.
use crate::mechanical_rules::dimension_range;
use boardstudio_core_mechanical::mechanical::change::MechanicalDimension;
use boardstudio_model::model::{
    BodyOp, BodyRole, DfmQuickFix, EnclosureArchitecture, ManufacturingProcessProfile,
    MechanicalAssembly, MechanicalConfiguration, MechanicalPartProcess, MechanicalPartProfile,
    MechanicalStabilizerOverride, MechanicalSwitchFamily, Mount, MountKind, Part, PartDescriptor,
    PartFieldDescriptor, ProjectDoc, Vec2,
};
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq)]
pub struct MechanicalProfileChoice {
    pub definition_id: String,
    pub name: String,
    pub source: String,
    pub family: Option<MechanicalSwitchFamily>,
    pub plate_to_pcb: f64,
    pub supported_thickness: Option<Vec2>,
    /// True only for a placed switch definition, whose fit family the user may choose.
    pub switch_family_selectable: bool,
    pub profile: MechanicalPartProfile,
    pub has_kicad_source: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MechanicalProfileTargetChoice {
    pub definition_id: String,
    pub name: String,
    pub switch_profile: bool,
    pub imported_geometry: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MechanicalProcessTarget {
    pub part_id: String,
    pub name: String,
    pub default_thickness: f64,
    pub process: Option<MechanicalPartProcess>,
    pub role: BodyRole,
    pub preset_configurable: bool,
    pub thickness_configurable: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MechanicalStabilizerFit {
    pub part_id: String,
    pub reference: String,
    pub key_units: f64,
    pub default: MechanicalStabilizerOverride,
    pub current: MechanicalStabilizerOverride,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MechanicalLayerRow {
    pub id: String,
    pub label: String,
    pub z: f64,
    pub thickness: f64,
    /// Present only when the displayed completed Case assembly contains a body with this id.
    pub resolved_body_thickness: Option<f64>,
    /// Retained from the last completed same-owner assembly while the inputs have changed.
    pub is_previous: bool,
    /// Core-emitted role; `None` for reference rows (PCB, battery) that are not case parts.
    pub role: Option<BodyRole>,
    /// Core-emitted editable fields; empty for reference rows without dimensions.
    pub editable_fields: Vec<PartFieldDescriptor>,
    pub process_configurable: bool,
    pub preset_configurable: bool,
    pub thickness_configurable: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MechanicalFitPart {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MountChoice {
    pub part_id: String,
    pub part_name: String,
    pub feature_id: String,
    pub kind: MountKind,
    pub x: f64,
    pub y: f64,
}

fn mount_kind_from_id(id: &str) -> MountKind {
    if id.starts_with("boss:") {
        MountKind::Boss
    } else {
        MountKind::Hole
    }
}

/// Generated parts and mounts the hardware and critical-fit selectors offer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MechanicalSceneRows {
    pub layers: Vec<MechanicalLayerRow>,
    pub fit_parts: Vec<MechanicalFitPart>,
    pub hardware_mounts: Vec<MountChoice>,
}

pub fn mechanical_layer_label(id: &str, _internal_gasket: bool) -> String {
    match id {
        "pcb" => "PCB".into(),
        _ => {
            let label = id.replace('-', " ");
            let mut chars = label.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(chars).collect()
            })
        }
    }
}

/// Rows of the resolved assembly; the current resolution precedes the previous display geometry.
pub fn project_scene_rows(
    display: Option<&MechanicalAssembly>,
    current: Option<&MechanicalAssembly>,
    internal_gasket: bool,
    is_previous: bool,
) -> Option<MechanicalSceneRows> {
    let (layer_assembly, layers_previous) =
        current.map_or((display, is_previous), |a| (Some(a), false));
    let layer_assembly = layer_assembly?;
    let layers = if layer_assembly.part_descriptors.is_empty() {
        layer_assembly
            .stack
            .iter()
            .map(|layer| MechanicalLayerRow {
                id: layer.id.clone(),
                label: mechanical_layer_label(&layer.id, internal_gasket),
                z: layer.z,
                thickness: layer.thickness,
                resolved_body_thickness: layer_assembly
                    .case
                    .bodies
                    .iter()
                    .find(|body| body.body.id == layer.id)
                    .map(|body| body.body.thickness),
                is_previous: layers_previous,
                role: None,
                editable_fields: Vec::new(),
                process_configurable: false,
                preset_configurable: false,
                thickness_configurable: false,
            })
            .collect()
    } else {
        let mut rows = visible_mechanical_layers(layer_assembly);
        for row in &mut rows {
            row.is_previous = layers_previous;
        }
        rows
    };
    let bodies = || {
        current
            .into_iter()
            .flat_map(|assembly| assembly.case.bodies.iter())
    };
    let part_name = |body: &boardstudio_model::model::CaseBody| {
        if body.name.is_empty() {
            body.id.clone()
        } else {
            body.name.clone()
        }
    };
    Some(MechanicalSceneRows {
        layers,
        fit_parts: bodies()
            .map(|body| MechanicalFitPart {
                id: body.body.id.clone(),
                name: part_name(&body.body),
            })
            .collect(),
        hardware_mounts: bodies()
            .flat_map(|body| {
                body.body
                    .ops
                    .iter()
                    .filter_map(|op| match op {
                        BodyOp::SubtractCylinder { id, at, .. }
                        | BodyOp::UnionCylinder { id, at, .. } => Some(MountChoice {
                            part_id: body.body.id.clone(),
                            part_name: part_name(&body.body),
                            feature_id: id.clone(),
                            kind: mount_kind_from_id(id),
                            x: at.x,
                            y: at.y,
                        }),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            })
            .collect(),
    })
}

/// Stack rows from Core-emitted part metadata: every descriptor becomes a row carrying
/// its role, editable fields and configurability flags, the PCB stack entry becomes a
/// reference row carrying `PcbThickness`, and any other undescribed stack entry (battery)
/// is carried as a bare reference row. Rows sort top-down by Z maximum so arbitrary
/// N-layer stacks display in true Z order.
pub fn visible_mechanical_layers(assembly: &MechanicalAssembly) -> Vec<MechanicalLayerRow> {
    let mut rows: Vec<MechanicalLayerRow> = assembly
        .part_descriptors
        .iter()
        .map(|descriptor| {
            // Prefer the canonical stack slab elevation when present so an integrated
            // plate frame (whose Lid body starts at the case floor) keeps its plate
            // slab elevation above the PCB.
            let stack_layer = assembly
                .stack
                .iter()
                .find(|layer| layer.id == descriptor.id);
            MechanicalLayerRow {
                id: descriptor.id.clone(),
                label: descriptor.label.clone(),
                z: stack_layer.map_or(descriptor.z_min, |layer| layer.z),
                thickness: stack_layer.map_or(descriptor.thickness, |layer| layer.thickness),
                resolved_body_thickness: assembly
                    .case
                    .bodies
                    .iter()
                    .find(|body| body.body.id == descriptor.id)
                    .map(|body| body.body.thickness),
                is_previous: false,
                role: Some(descriptor.role),
                editable_fields: descriptor.editable_fields.clone(),
                process_configurable: descriptor.process_configurable,
                preset_configurable: descriptor.preset_configurable,
                thickness_configurable: descriptor.thickness_configurable,
            }
        })
        .collect();
    for layer in &assembly.stack {
        if rows.iter().any(|row| row.id == layer.id) {
            continue;
        }
        // The PCB is the electrical reference plane, not a case part, so it carries no
        // BodyRole; its row still edits the configured PCB thickness.
        let editable_fields = if layer.id == "pcb" {
            let (min, max, step) = dimension_range(MechanicalDimension::PcbThickness);
            vec![PartFieldDescriptor {
                field: MechanicalDimension::PcbThickness,
                label: "PCB thickness".to_owned(),
                value: layer.thickness,
                min,
                max,
                step,
                unit: "mm".to_owned(),
            }]
        } else {
            Vec::new()
        };
        rows.push(MechanicalLayerRow {
            id: layer.id.clone(),
            label: mechanical_layer_label(&layer.id, false),
            z: layer.z,
            thickness: layer.thickness,
            resolved_body_thickness: None,
            is_previous: false,
            role: None,
            editable_fields,
            process_configurable: false,
            preset_configurable: false,
            thickness_configurable: false,
        });
    }
    rows.sort_by(|a, b| (b.z + b.thickness).total_cmp(&(a.z + a.thickness)));
    rows
}

/// One row of the stackup preview: a resolved part plus the PCB reference plane.
#[derive(Clone, Debug, PartialEq)]
pub struct StackupPreviewRow {
    pub id: String,
    pub label: String,
    /// `None` for the PCB reference row, which is not a case part.
    pub role: Option<BodyRole>,
    pub thickness: f64,
    pub z_max: f64,
}

/// Preview rows for resolved descriptors with the PCB reference plane inserted at its true
/// Z position (`z_max == 0`), sorted top-down by slab elevation (not wall extent) so walled
/// trays sort below the PCB and integrated plate frames stay above it. Per-pad gasket
/// elements and mounting spacers are omitted from the vertical cross-section preview.
pub fn stackup_preview_rows(
    descriptors: &[PartDescriptor],
    pcb_thickness: f64,
) -> Vec<StackupPreviewRow> {
    stackup_preview_rows_with_stack(descriptors, &[], pcb_thickness)
}

/// Stackup preview rows using both Core-emitted part descriptors and canonical stack slab
/// elevations (so integrated plate frames and batteries appear at their true vertical bands).
pub fn stackup_preview_rows_with_stack(
    descriptors: &[PartDescriptor],
    stack: &[boardstudio_model::model::MechanicalStackLayer],
    pcb_thickness: f64,
) -> Vec<StackupPreviewRow> {
    let mut rows: Vec<StackupPreviewRow> = descriptors
        .iter()
        .filter(|descriptor| {
            descriptor.thickness > 0.0
                && !matches!(descriptor.role, BodyRole::GasketElement | BodyRole::Spacer)
        })
        .map(|descriptor| {
            let stack_layer = stack.iter().find(|layer| layer.id == descriptor.id);
            let slab_z = stack_layer.map_or(descriptor.z_min, |layer| layer.z);
            let slab_thickness = stack_layer.map_or(descriptor.thickness, |layer| layer.thickness);
            StackupPreviewRow {
                id: descriptor.id.clone(),
                label: descriptor.label.clone(),
                role: Some(descriptor.role),
                thickness: slab_thickness,
                z_max: slab_z + slab_thickness,
            }
        })
        .collect();
    if pcb_thickness > 0.0 {
        rows.push(StackupPreviewRow {
            id: "pcb".to_owned(),
            label: "PCB".to_owned(),
            role: None,
            thickness: pcb_thickness,
            z_max: 0.0,
        });
    }
    if let Some(battery) = stack
        .iter()
        .find(|layer| layer.id == "battery" && layer.thickness > 0.0)
    {
        rows.push(StackupPreviewRow {
            id: battery.id.clone(),
            label: "Battery".to_owned(),
            role: None,
            thickness: battery.thickness,
            z_max: battery.z + battery.thickness,
        });
    }
    rows.sort_by(|a, b| b.z_max.total_cmp(&a.z_max));
    rows
}

/// Reads the live current value for a descriptor's editable dimension from the latest
/// configuration so previous-geometry inspector rows always display current editable values.
pub fn live_dimension_value(
    configuration: &MechanicalConfiguration,
    field: MechanicalDimension,
    fallback: f64,
) -> f64 {
    match field {
        MechanicalDimension::PlateThickness => configuration.plate_thickness,
        MechanicalDimension::PlateFoamThickness => configuration.plate_foam_thickness,
        MechanicalDimension::PcbThickness => configuration.pcb_thickness,
        MechanicalDimension::BottomFoamThickness => configuration.bottom_foam_thickness,
        MechanicalDimension::BottomThickness => configuration.bottom_thickness,
        MechanicalDimension::WallThickness => configuration.wall_thickness,
        MechanicalDimension::Clearance => configuration.clearance,
        _ => fallback,
    }
}

/// Stable `data-role` slug for a stackup row; the PCB reference row reports `"pcb"`.
pub fn body_role_slug(role: Option<BodyRole>) -> &'static str {
    match role {
        None => "pcb",
        Some(BodyRole::Plate) => "plate",
        Some(BodyRole::TopCase) => "top-case",
        Some(BodyRole::BottomCase) => "bottom-case",
        Some(BodyRole::MidLayer) => "mid-layer",
        Some(BodyRole::Weight) => "weight",
        Some(BodyRole::SidePanel) => "side-panel",
        Some(BodyRole::Badge) => "badge",
        Some(BodyRole::PortInsert) => "port-insert",
        Some(BodyRole::Foam) => "foam",
        Some(BodyRole::GasketElement) => "gasket-element",
        Some(BodyRole::Spacer) => "spacer",
    }
}

/// Core-emitted quick fixes for one finding, in emission order.
pub fn dfm_quick_fixes_for_finding<'a>(
    quick_fixes: &'a [DfmQuickFix],
    finding_id: &'a str,
) -> impl Iterator<Item = &'a DfmQuickFix> + 'a {
    quick_fixes
        .iter()
        .filter(move |fix| fix.finding_id == finding_id)
}

fn is_switch(document: &ProjectDoc, definition_id: &str) -> bool {
    document
        .definitions
        .iter()
        .find(|definition| definition.id == definition_id)
        .is_some_and(|definition| {
            boardstudio_core_mechanical::mechanical::rules::is_switch_definition(definition, None)
        })
}

pub fn profile_choices(
    document: &ProjectDoc,
    configuration: &MechanicalConfiguration,
) -> Vec<MechanicalProfileChoice> {
    let Some(board) = document
        .boards
        .iter()
        .find(|board| board.id == configuration.board_id)
    else {
        return Vec::new();
    };
    configuration
        .profiles
        .iter()
        .map(|profile| {
            let definition = document
                .definitions
                .iter()
                .find(|definition| definition.id == profile.definition_id);
            MechanicalProfileChoice {
                definition_id: profile.definition_id.clone(),
                name: definition.map_or_else(
                    || profile.definition_id.clone(),
                    |definition| definition.name.clone(),
                ),
                source: profile.source.clone(),
                family: profile.switch_family,
                plate_to_pcb: profile.plate_to_pcb,
                supported_thickness: profile.supported_thickness,
                switch_family_selectable: document.parts.iter().any(|part: &Part| {
                    board.part_ids.contains(&part.id)
                        && part.definition_id == profile.definition_id
                        && is_switch(document, &part.definition_id)
                }),
                profile: profile.clone(),
                has_kicad_source: definition
                    .is_some_and(|definition| definition.kicad_source.is_some()),
            }
        })
        .collect()
}

/// Placed definitions on the board that have no profile yet.
pub fn profile_targets(
    document: &ProjectDoc,
    board_id: &str,
    configuration: Option<&MechanicalConfiguration>,
) -> Vec<MechanicalProfileTargetChoice> {
    let (Some(board), Some(configuration)) = (
        document.boards.iter().find(|board| board.id == board_id),
        configuration,
    ) else {
        return Vec::new();
    };
    let assigned: HashSet<&str> = configuration
        .profiles
        .iter()
        .map(|profile| profile.definition_id.as_str())
        .collect();
    let mut seen = HashSet::new();
    document
        .parts
        .iter()
        .filter(|part| {
            board.part_ids.contains(&part.id) && seen.insert(part.definition_id.as_str())
        })
        .filter(|part| !assigned.contains(part.definition_id.as_str()))
        .filter_map(|part| {
            let definition = document
                .definitions
                .iter()
                .find(|definition| definition.id == part.definition_id)?;
            Some(MechanicalProfileTargetChoice {
                definition_id: definition.id.clone(),
                name: definition.name.clone(),
                switch_profile: is_switch(document, &definition.id),
                imported_geometry: definition.kicad_source.is_some(),
            })
        })
        .collect()
}

/// Per-part manufacturing targets: resolved Core-emitted descriptors win whenever the
/// assembly is available, so arbitrary new enclosure parts (mid layers, weights, side
/// panels, sandwich layers) appear with zero UI changes; otherwise a minimal
/// configuration-derived fallback keeps the section usable before first resolution.
pub fn process_targets(
    configuration: &MechanicalConfiguration,
    assembly: Option<&MechanicalAssembly>,
) -> Vec<MechanicalProcessTarget> {
    let process = |part_id: &str| {
        configuration
            .part_processes
            .iter()
            .flatten()
            .find(|process| process.part_id == part_id)
            .cloned()
    };
    if let Some(assembly) = assembly.filter(|assembly| !assembly.part_descriptors.is_empty()) {
        let mut targets: Vec<MechanicalProcessTarget> = assembly
            .part_descriptors
            .iter()
            .filter(|descriptor| descriptor.process_configurable)
            .map(|descriptor| MechanicalProcessTarget {
                part_id: descriptor.id.clone(),
                name: descriptor.label.clone(),
                default_thickness: descriptor.thickness,
                process: process(&descriptor.id),
                role: descriptor.role,
                preset_configurable: descriptor.preset_configurable,
                thickness_configurable: descriptor.thickness_configurable,
            })
            .collect();
        // Keep disabled (0 mm) foam targets configurable in Manufacturing so users can
        // re-enable them or keep their material choices without losing the card.
        for (part_id, name, default_thickness) in [
            (
                "plate-foam",
                "Plate foam",
                configuration.plate_foam_thickness,
            ),
            (
                "bottom-foam",
                "Bottom foam",
                configuration.bottom_foam_thickness,
            ),
        ] {
            if !targets.iter().any(|target| target.part_id == part_id) {
                targets.push(MechanicalProcessTarget {
                    part_id: part_id.to_owned(),
                    name: name.to_owned(),
                    default_thickness,
                    process: process(part_id),
                    role: BodyRole::Foam,
                    preset_configurable: false,
                    thickness_configurable: true,
                });
            }
        }
        return targets;
    }
    let mut seeds = vec![
        (
            BodyRole::Plate,
            "plate",
            "plate",
            configuration.plate_thickness,
        ),
        (
            BodyRole::Foam,
            "plate-foam",
            "plate foam",
            configuration.plate_foam_thickness,
        ),
        (
            BodyRole::Foam,
            "bottom-foam",
            "bottom foam",
            configuration.bottom_foam_thickness,
        ),
        (
            BodyRole::BottomCase,
            "bottom",
            "bottom",
            configuration.bottom_thickness,
        ),
    ];
    if configuration.architecture.is_gasket() {
        seeds.push((
            BodyRole::TopCase,
            "top-case",
            BodyRole::TopCase.default_label(),
            configuration.plate_thickness,
        ));
    }
    if boardstudio_core_mechanical::mechanical::rules::uses_sheet_bottom(configuration)
        && matches!(
            configuration.architecture,
            EnclosureArchitecture::Rigid {
                middle_frame: true,
                ..
            }
        )
    {
        seeds.push((
            BodyRole::MidLayer,
            "middle-frame",
            BodyRole::MidLayer.default_label(),
            configuration.plate_thickness,
        ));
    }
    seeds
        .into_iter()
        .map(
            |(role, part_id, name, default_thickness)| MechanicalProcessTarget {
                part_id: part_id.to_owned(),
                name: name.to_owned(),
                default_thickness,
                process: process(part_id),
                role,
                preset_configurable: !role.is_soft_element(),
                thickness_configurable: !matches!(role, BodyRole::TopCase | BodyRole::MidLayer),
            },
        )
        .collect()
}

/// Wide MX keys on the board that still need a stabilizer decision.
pub fn stabilizer_fits(
    document: &ProjectDoc,
    configuration: &MechanicalConfiguration,
) -> Vec<MechanicalStabilizerFit> {
    boardstudio_core_mechanical::mechanical::rules::mx_stabilizer_candidates(
        document,
        &configuration.board_id,
        Some(configuration),
    )
    .into_iter()
    .map(|candidate| {
        let mut current = configuration
            .stabilizers
            .iter()
            .flatten()
            .find(|stabilizer| stabilizer.part_id == candidate.part_id)
            .cloned()
            .unwrap_or_else(|| candidate.default.clone());
        current.units = candidate.default.units;
        current.rotation = candidate.default.rotation;
        MechanicalStabilizerFit {
            part_id: candidate.part_id,
            reference: candidate.reference,
            key_units: candidate.key_units,
            default: candidate.default,
            current,
        }
    })
    .collect()
}

/// Parts a critical fit can name; the resolved assembly's bodies win once available.
pub fn critical_fit_parts(
    configuration: &MechanicalConfiguration,
    resolved: &[MechanicalFitPart],
    is_resolved: bool,
) -> Vec<MechanicalFitPart> {
    if is_resolved {
        return resolved.to_vec();
    }
    let is_sandwich = matches!(
        configuration.architecture,
        boardstudio_model::model::EnclosureArchitecture::Sandwich { .. }
    );
    let is_plateless = matches!(
        configuration.architecture,
        boardstudio_model::model::EnclosureArchitecture::Gasket {
            plate_mode: boardstudio_model::model::PlateMode::Plateless,
            ..
        }
    );
    [
        (!is_plateless).then_some(("plate", "Plate")),
        (!is_sandwich && !is_plateless && configuration.plate_foam_thickness > 0.0)
            .then_some(("plate-foam", "Plate foam")),
        (!is_sandwich && configuration.bottom_foam_thickness > 0.0)
            .then_some(("bottom-foam", "Bottom foam")),
        Some(("bottom", "Bottom")),
        matches!(
            configuration.architecture,
            EnclosureArchitecture::Rigid {
                bottom_style: boardstudio_model::model::MechanicalBottomStyle::Sheet,
                middle_frame: true,
                ..
            }
        )
        .then_some(("middle-frame", "Middle frame")),
    ]
    .into_iter()
    .flatten()
    .map(|(id, name)| MechanicalFitPart {
        id: id.to_owned(),
        name: name.to_owned(),
    })
    .collect()
}

/// Mounts hardware can link to; the resolved bodies win, otherwise the configured mounts.
pub fn hardware_mount_choices(
    configuration: &MechanicalConfiguration,
    resolved: &[MountChoice],
) -> Vec<MountChoice> {
    if !resolved.is_empty() {
        return resolved.to_vec();
    }
    let choice = |part_id: &str, part_name: &str, mount: &Mount| MountChoice {
        part_id: part_id.to_owned(),
        part_name: part_name.to_owned(),
        feature_id: mount.id.clone(),
        kind: mount.kind.clone(),
        x: mount.at.x,
        y: mount.at.y,
    };
    let (part_id, part_name) = if matches!(
        configuration.architecture,
        EnclosureArchitecture::Rigid { .. }
    ) {
        ("plate", "Plate")
    } else {
        ("bottom", "Bottom")
    };
    let suspension = (!configuration.architecture.is_gasket())
        .then_some(&configuration.mounts)
        .into_iter()
        .flatten()
        .map(|mount| choice(part_id, part_name, mount));
    let closure = configuration
        .active_closure_mounts()
        .map(|entry| choice("bottom", "Bottom", &entry.mount));
    suspension.chain(closure).collect()
}

#[derive(Clone, PartialEq)]
pub(crate) struct AutoPortRow {
    pub(crate) part_id: String,
    pub(crate) label: String,
    pub(crate) enabled: bool,
}

pub(crate) fn auto_port_rows(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
) -> Vec<AutoPortRow> {
    boardstudio_core_mechanical::mechanical::auto_port_candidates(document, &config.board_id)
        .map(|(part, label)| AutoPortRow {
            part_id: part.id.clone(),
            label: format!("{} · {label}", part.reference),
            enabled: !config.disabled_auto_ports.contains(&part.id),
        })
        .collect()
}

pub(crate) fn process_material_options(process: &MechanicalPartProcess) -> Vec<(String, String)> {
    let profile = process
        .profile
        .or_else(|| ManufacturingProcessProfile::from_material(&process.method, &process.material));
    let mut materials = profile.map_or_else(Vec::new, |profile| {
        profile
            .material_options()
            .iter()
            .map(|material| (*material).to_owned())
            .collect()
    });
    // Keep a legacy material alias visibly selected until the user changes it.
    if !materials.contains(&process.material) {
        materials.insert(0, process.material.clone());
    }
    materials
        .into_iter()
        .map(|material| (material.clone(), material))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn configuration() -> MechanicalConfiguration {
        serde_json::from_value(json!({
            "boardId": "board", "method": "printed",
            "architecture": {
                "kind": "rigid", "integratedPlateFrame": false,
                "bottomStyle": "sheet", "middleFrame": true
            },
            "plateThickness": 1.5, "plateFoamThickness": 3.0,
            "pcbThickness": 1.6, "bottomFoamThickness": 0.0, "bottomThickness": 3.0,
            "plateToPcb": 3.5, "wallThickness": 2.0, "clearance": 0.3,
            "mounts": [{"id": "m1", "at": {"x": 1.0, "y": 2.0}, "kind": "hole", "holeDiameter": 2.2}],
            "closureMounts": [], "profiles": []
        }))
        .unwrap()
    }

    fn assembly(thickness: f64) -> MechanicalAssembly {
        serde_json::from_value(json!({
            "revision": 1, "case": { "revision": 1, "bodies": [] },
            "stack": [{ "id": "plate", "z": 3.5, "thickness": thickness }],
            "suggestedMounts": [], "nominalPlateContours": [], "plateContours": [], "diagnostics": []
        }))
        .unwrap()
    }

    #[test]
    fn current_resolution_layers_precede_previous_display_layers() {
        let (previous, current) = (assembly(1.5), assembly(2.0));
        let rows = project_scene_rows(Some(&previous), Some(&current), false, true).unwrap();
        assert_eq!(
            (rows.layers[0].thickness, rows.layers[0].is_previous),
            (2.0, false)
        );
        let fallback = project_scene_rows(Some(&previous), None, false, true).unwrap();
        assert_eq!(
            (fallback.layers[0].thickness, fallback.layers[0].is_previous),
            (1.5, true)
        );
        assert!(project_scene_rows(None, None, false, false).is_none());
    }

    #[test]
    fn selectors_fall_back_to_the_configured_geometry_until_resolved() {
        let c = configuration();
        let ids: Vec<_> = critical_fit_parts(&c, &[], false)
            .into_iter()
            .map(|part| part.id)
            .collect();
        assert_eq!(ids, ["plate", "plate-foam", "bottom", "middle-frame"]);
        let mounts = hardware_mount_choices(&c, &[]);
        assert_eq!(
            (mounts[0].part_id.as_str(), mounts[0].feature_id.as_str()),
            ("plate", "m1")
        );
        let resolved = [MechanicalFitPart {
            id: "x".into(),
            name: "X".into(),
        }];
        assert_eq!(critical_fit_parts(&c, &resolved, true), resolved);
    }

    #[test]
    fn hardware_mount_choices_excludes_foreign_closure_mounts() {
        use boardstudio_model::model::{ClosureMount, ClosureMountKind};

        let mut c = configuration();
        c.mounts.clear();
        let screw = ClosureMount::new(
            ClosureMountKind::Screw,
            Mount {
                id: "closure:outline-0:0".into(),
                at: Vec2 { x: 1.0, y: 2.0 },
                kind: MountKind::Hole,
                hole_diameter: 2.2,
                boss_diameter: None,
                height: None,
            },
        );
        let magnet = ClosureMount::new(
            ClosureMountKind::Magnet,
            Mount {
                id: "magnet:outline-0:0".into(),
                at: Vec2 { x: 3.0, y: 4.0 },
                kind: MountKind::Hole,
                hole_diameter: 3.1,
                boss_diameter: Some(5.5),
                height: None,
            },
        );
        c.closure_mounts = Some(vec![screw, magnet]);

        // A rigid tray authorizes the screw mounts; the magnet stays foreign.
        let ids = |cfg: &MechanicalConfiguration| -> Vec<String> {
            hardware_mount_choices(cfg, &[])
                .into_iter()
                .map(|m| m.feature_id)
                .collect()
        };
        assert_eq!(ids(&c), ["closure:outline-0:0"]);

        c.architecture = boardstudio_model::model::EnclosureArchitecture::Gasket {
            style: boardstudio_model::model::GasketStyle::PoronStrip,
            carrier: boardstudio_model::model::GasketCarrier::Pcb,
            plate_mode: boardstudio_model::model::PlateMode::Plated,
            compression: boardstudio_model::model::GasketCompressionSpec::poron_default(),
            closure: boardstudio_model::model::CaseClosureSpec::Magnets {
                diameter_mm: 3.0,
                depth_mm: 2.1,
                step_height_mm: 3.0,
                radial_clearance_mm: 0.15,
                min_per_half: 4,
            },
            tuning: Default::default(),
            pad: Default::default(),
            two_piece: None,
        };
        assert_eq!(ids(&c), ["magnet:outline-0:0"]);

        c.architecture = boardstudio_model::model::EnclosureArchitecture::Gasket {
            style: boardstudio_model::model::GasketStyle::PoronStrip,
            carrier: boardstudio_model::model::GasketCarrier::Pcb,
            plate_mode: boardstudio_model::model::PlateMode::Plated,
            compression: boardstudio_model::model::GasketCompressionSpec::poron_default(),
            closure: boardstudio_model::model::CaseClosureSpec::default_magnetic_rails(),
            tuning: Default::default(),
            pad: Default::default(),
            two_piece: None,
        };
        assert!(ids(&c).is_empty());
    }

    #[test]
    fn process_targets_default_to_the_layer_thickness() {
        let mut c = configuration();
        let mut doc = ProjectDoc::empty("d", "d");
        doc.parts.push(
            serde_json::from_value(serde_json::json!({
                "id": "sw-1",
                "definitionId": "switch",
                "reference": "SW1",
                "pose": { "at": { "x": 0.0, "y": 0.0 }, "rotation": 0.0 },
                "side": "front"
            }))
            .unwrap(),
        );
        let targets = process_targets(&c, None);
        assert_eq!(
            targets
                .iter()
                .find(|t| t.part_id == "bottom")
                .unwrap()
                .default_thickness,
            3.0
        );
        assert!(
            !targets.iter().any(|t| t.part_id == "sw-1"),
            "electrical PCB parts must not leak into Case process targets"
        );
        assert!(targets.iter().all(|t| t.process.is_none()));
        assert!(profile_targets(&doc, "board", Some(&c)).is_empty());
        assert!(stabilizer_fits(&doc, &c).is_empty());

        c.architecture = boardstudio_model::model::EnclosureArchitecture::Gasket {
            style: boardstudio_model::model::GasketStyle::PoronStrip,
            carrier: boardstudio_model::model::GasketCarrier::Plate,
            plate_mode: boardstudio_model::model::PlateMode::Plated,
            compression: boardstudio_model::model::GasketCompressionSpec::poron_default(),
            closure: boardstudio_model::model::CaseClosureSpec::default_screws(),
            tuning: Default::default(),
            pad: Default::default(),
            two_piece: None,
        };
        let gasket_targets = process_targets(&c, None);
        assert_eq!(
            gasket_targets
                .iter()
                .find(|t| t.part_id == "top-case")
                .map(|t| t.name.as_str()),
            Some("Top case")
        );

        c.architecture = boardstudio_model::model::EnclosureArchitecture::Rigid {
            integrated_plate_frame: false,
            bottom_style: boardstudio_model::model::MechanicalBottomStyle::Sheet,
            middle_frame: true,
        };
        c.part_processes = Some(vec![
            boardstudio_core_mechanical::mechanical::default_layer_process(
                "bottom",
                boardstudio_model::model::PlateMethod::CutSheet,
                3.0,
            ),
        ]);
        assert!(
            process_targets(&c, None)
                .iter()
                .any(|t| t.part_id == "middle-frame"),
            "sheet-process bottom with middle_frame should expose middle-frame target"
        );
    }
}

#[cfg(test)]
mod behavior_tests;
