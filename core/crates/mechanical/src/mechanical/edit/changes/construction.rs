//! Case-body construction, battery, process and profile-engagement changes.
use super::super::processes::{
    is_process_target, process_default_thickness, process_mut, stabilizer_target_exists,
};
use super::super::validation::{set_dimension, upsert_item, validate_dimension};
use crate::mechanical::gasket::shared::{canonical_tab_sites, outer_rings};
use crate::mechanical::inputs::fit_battery;
use crate::mechanical::part_geometry::resized_battery_exit;
use crate::mechanical::placement::BatteryFit;
use crate::mechanical::profiles::material_is_valid;
use crate::model::*;
use boardstudio_model::mechanical::change::{
    MechanicalChange, MechanicalDimension, MechanicalTarget,
};
use std::collections::BTreeSet;

/// Applies one change in this domain, or `None` when another domain owns it.
pub(super) fn try_apply(
    configuration: &mut MechanicalConfiguration,
    change: &MechanicalChange,
    document: &mut ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
    board_id: &str,
    changed: &mut Vec<String>,
) -> Result<Option<()>, String> {
    if let Some(()) = try_apply_battery(configuration, change, document, board_contours, target)? {
        return Ok(Some(()));
    }
    if let Some(()) = try_apply_body_and_architecture(
        configuration,
        change,
        document,
        board_contours,
        board_id,
        changed,
    )? {
        return Ok(Some(()));
    }
    if let Some(()) = try_apply_process(configuration, change, document, board_id, changed)? {
        return Ok(Some(()));
    }
    try_apply_part_mounting(configuration, change, document, board_id, changed)
}

fn try_apply_battery(
    configuration: &mut MechanicalConfiguration,
    change: &MechanicalChange,
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
) -> Result<Option<()>, String> {
    match change {
        MechanicalChange::SetBatteryEnabled(enabled) => {
            if document
                .hardware
                .as_ref()
                .is_some_and(|hardware| hardware.transport == HardwareTransport::Wireless)
            {
                return Err(
                    "Wireless battery envelopes are managed by the wireless configuration.".into(),
                );
            }
            if *enabled {
                if configuration.battery.is_some() {
                    return Err("A battery envelope is already configured.".into());
                }
                let battery = crate::mechanical::inputs::manual_battery(
                    document,
                    board_contours,
                    target,
                    configuration,
                )?;
                configuration.battery_height = battery.size.z;
                configuration.battery = Some(battery);
            } else {
                if configuration.battery.is_none() {
                    return Err("There is no battery envelope to remove.".into());
                }
                configuration.battery = None;
                configuration.battery_height = 0.0;
            }
        }
        MechanicalChange::SetBatteryPreset(preset) => {
            let mut battery = configuration
                .battery
                .clone()
                .ok_or("Add a battery envelope before choosing its size.")?;
            if let Some(id) = preset {
                let preset =
                    battery_preset(id).ok_or_else(|| format!("Unknown battery size {id:?}."))?;
                let fit = BatteryFit {
                    size: preset.size,
                    cable_width: battery.cable_width,
                    near: Some(battery.at),
                };
                // A size that fits nowhere stays where it was, resized in place, so
                // the user can still drag it; resolution reports the conflict.
                battery = fit_battery(document, board_contours, target, configuration, &fit)?
                    .unwrap_or_else(|| MechanicalBattery {
                        cable_exit: resized_battery_exit(&battery, preset.size),
                        size: preset.size,
                        ..battery
                    });
            }
            battery.preset = preset.clone();
            configuration.battery_height = battery.size.z;
            configuration.battery = Some(battery);
        }
        MechanicalChange::SetBatteryPlacement { at, cable_exit } => {
            for value in [at.x, at.y, cable_exit.x, cable_exit.y] {
                validate_dimension(MechanicalDimension::BatteryPositionX, value)?;
            }
            let battery = configuration
                .battery
                .as_mut()
                .ok_or("The battery envelope was removed before this move.")?;
            battery.at = *at;
            battery.cable_exit = *cable_exit;
        }
        MechanicalChange::AutoPlaceBattery => {
            let battery = configuration
                .battery
                .clone()
                .ok_or("Add a battery envelope before auto-placing it.")?;
            let fit = BatteryFit {
                size: battery.size,
                cable_width: battery.cable_width,
                near: None,
            };
            let placed = fit_battery(document, board_contours, target, configuration, &fit)?
                .ok_or_else(|| {
                    format!(
                        "No clear underside fits a {} × {} mm battery on this board.",
                        battery.size.x, battery.size.y
                    )
                })?;
            configuration.battery = Some(MechanicalBattery {
                preset: battery.preset,
                ..placed
            });
        }
        _ => return Ok(None),
    }
    Ok(Some(()))
}

fn try_apply_body_and_architecture(
    configuration: &mut MechanicalConfiguration,
    change: &MechanicalChange,
    document: &mut ProjectDoc,
    board_contours: &[BoardContours],
    board_id: &str,
    changed: &mut Vec<String>,
) -> Result<Option<()>, String> {
    match change {
        MechanicalChange::SetMethod(method) => configuration.method = method.clone(),
        MechanicalChange::SetBottomStyle(style) => {
            configuration.bottom_style = Some(style.clone());
        }
        MechanicalChange::SetMiddleFrame(enabled) => {
            configuration.middle_frame = Some(*enabled);
        }
        MechanicalChange::SetIntegratedPlateFrame(enabled) => {
            configuration.integrated_plate_frame = *enabled;
        }
        MechanicalChange::SetTrayProfile(profile) => {
            configuration.tray_profile = Some(*profile);
            configuration.tray_rim_height = None;
        }
        MechanicalChange::SetTrayRimHeight(height) => {
            if let Some(height) = height
                && (!height.is_finite() || *height <= 0.0)
            {
                return Err("The tray rim height must be finite and positive.".into());
            }
            configuration.tray_rim_height = *height;
        }
        MechanicalChange::SetArchitecture(architecture) => {
            let was_gasket = configuration.mount == MechanicalMount::Gasket
                || matches!(
                    configuration.architecture,
                    Some(EnclosureArchitecture::Gasket { .. })
                );
            if let Some(arch) = architecture {
                arch.validate()?;
                match arch {
                    EnclosureArchitecture::Tray => {
                        configuration.mount = MechanicalMount::Tray;
                        configuration.tray_profile = None;
                        configuration.tray_rim_height = None;
                    }
                    EnclosureArchitecture::Rigid {
                        integrated_plate_frame,
                        bottom_style,
                        middle_frame,
                    } => {
                        configuration.mount = MechanicalMount::Rigid;
                        configuration.integrated_plate_frame = *integrated_plate_frame;
                        if bottom_style.is_some() {
                            configuration.bottom_style = bottom_style.clone();
                        }
                        configuration.middle_frame = Some(*middle_frame);
                    }
                    EnclosureArchitecture::Gasket { .. } => {
                        configuration.mount = MechanicalMount::Gasket;
                        configuration.integrated_plate_frame = false;
                    }
                    EnclosureArchitecture::TopMount { .. }
                    | EnclosureArchitecture::BottomMount { .. }
                    | EnclosureArchitecture::IntegratedPlate { .. }
                    | EnclosureArchitecture::Sandwich { .. }
                    | EnclosureArchitecture::TwoPiece { .. } => {
                        configuration.mount = MechanicalMount::Rigid;
                    }
                }
                if was_gasket && !matches!(arch, EnclosureArchitecture::Gasket { .. }) {
                    super::mounts::cleanup_gasket_state(configuration);
                }
            }
            configuration.architecture = architecture.clone();
            if matches!(
                architecture,
                Some(EnclosureArchitecture::Gasket {
                    carrier: GasketCarrier::Pcb,
                    ..
                })
            ) {
                auto_place_gasket_tabs(document, board_contours, board_id, changed)?;
            }
        }
        MechanicalChange::SetAttachments(attachments) => {
            attachments.validate()?;
            configuration.attachments = attachments.clone();
        }
        MechanicalChange::SetExteriorProfile(profile) => {
            profile.validate()?;
            configuration.exterior_profile = profile.clone();
        }
        MechanicalChange::SetDimension { field, value } => {
            if matches!(
                *field,
                MechanicalDimension::GasketSupportLength | MechanicalDimension::GasketSupportWidth
            ) {
                return Err(
                    "Gasket support dimensions require a current support selection.".into(),
                );
            }
            if matches!(
                *field,
                MechanicalDimension::OpeningBottomZ
                    | MechanicalDimension::OpeningHeight
                    | MechanicalDimension::OpeningPointX
                    | MechanicalDimension::OpeningPointY
            ) {
                return Err(
                    "Opening dimensions require a current access opening selection.".into(),
                );
            }
            validate_dimension(*field, *value)?;
            set_dimension(configuration, *field, *value)?;
        }
        _ => return Ok(None),
    }
    Ok(Some(()))
}

fn try_apply_process(
    configuration: &mut MechanicalConfiguration,
    change: &MechanicalChange,
    document: &ProjectDoc,
    board_id: &str,
    changed: &mut Vec<String>,
) -> Result<Option<()>, String> {
    match change {
        MechanicalChange::AddProcessOverride { part_id } => {
            if !is_process_target(part_id) {
                return Err("The selected Case part is no longer available.".into());
            }
            if configuration
                .part_processes
                .iter()
                .flatten()
                .any(|process| process.part_id == *part_id)
            {
                return Err("A process override already exists for this part.".into());
            }
            let thickness = process_default_thickness(configuration, part_id);
            let method = if part_id.ends_with("foam") {
                PlateMethod::CutSheet
            } else {
                configuration.method.clone()
            };
            configuration
                .part_processes
                .get_or_insert_with(Vec::new)
                .push(crate::mechanical::profiles::default_layer_process(
                    part_id, method, thickness,
                ));
            changed.push(part_id.clone());
        }
        MechanicalChange::RemoveProcessOverride { part_id } => {
            let processes = configuration.part_processes.as_mut().ok_or_else(|| {
                "The selected process override is no longer available.".to_owned()
            })?;
            let previous_len = processes.len();
            processes.retain(|process| process.part_id != *part_id);
            if processes.len() == previous_len {
                return Err("The selected process override is no longer available.".into());
            }
            changed.push(part_id.clone());
        }
        MechanicalChange::SetProcessMethod { part_id, method } => {
            if !is_process_target(part_id) || part_id.ends_with("foam") {
                return Err("The selected process method is not available.".into());
            }
            if part_id == "plate" {
                configuration.method = method.clone();
            } else {
                let process = process_mut(configuration, part_id)?;
                let previous_method = process.method.clone();
                process.method = method.clone();
                if previous_method != *method
                    && !material_is_valid(part_id, method, &process.material)
                {
                    process.material =
                        crate::mechanical::profiles::default_material(part_id, method).into();
                }
            }
            changed.push(part_id.clone());
        }
        MechanicalChange::SetProcessMaterial { part_id, material } => {
            let process = process_mut(configuration, part_id)?;
            if !material_is_valid(part_id, &process.method, material) {
                return Err("The selected material is not available for this process.".into());
            }
            process.material = material.clone();
            let selected = ManufacturingProcessProfile::from_material(&process.method, material);
            let default = ManufacturingProcessProfile::from_material(
                &process.method,
                crate::mechanical::profiles::default_material(part_id, &process.method),
            );
            if process.profile.is_some() || selected != default {
                process.profile = selected;
            }
            changed.push(part_id.clone());
        }
        MechanicalChange::SetManufacturingPreset { part_id, profile } => {
            if !is_process_target(part_id) || part_id.ends_with("foam") {
                return Err(
                    "The selected manufacturing preset is not available for this part.".into(),
                );
            }
            let method = profile.method();
            let thickness = process_default_thickness(configuration, part_id);
            let processes = configuration.part_processes.get_or_insert_with(Vec::new);
            let existing = processes.iter().find(|process| process.part_id == *part_id);
            let thickness = existing.map_or(thickness, |process| process.thickness);
            let material = existing
                .filter(|process| {
                    ManufacturingProcessProfile::from_material(&method, &process.material)
                        == Some(*profile)
                })
                .map_or_else(
                    || profile.material_options()[0].into(),
                    |process| process.material.clone(),
                );
            upsert_item(
                processes,
                MechanicalPartProcess {
                    part_id: part_id.clone(),
                    method: method.clone(),
                    material,
                    thickness,
                    constraints_version: crate::mechanical::dfm::JLC_VERSION.into(),
                    profile: Some(*profile),
                },
                |process| &process.part_id,
            );
            if part_id == "plate" {
                configuration.method = method;
            }
            changed.push(part_id.clone());
        }
        MechanicalChange::SetProcessThickness { part_id, thickness } => {
            if !is_process_target(part_id) {
                return Err("The selected Case part is no longer available.".into());
            }
            if !crate::mechanical::rules::has_configurable_process_thickness(part_id) {
                return Err(
                    "This part's thickness is derived from the resolved assembly envelope.".into(),
                );
            }
            let min = if part_id.ends_with("foam") { 0.0 } else { 0.1 };
            if !thickness.is_finite() || *thickness < min {
                return Err(if min == 0.0 {
                    "Foam thickness must be finite and nonnegative.".into()
                } else {
                    "Finished thickness must be at least 0.1 mm.".into()
                });
            }
            match part_id.as_str() {
                "plate" => configuration.plate_thickness = *thickness,
                "plate-foam" => configuration.plate_foam_thickness = *thickness,
                "bottom-foam" => configuration.bottom_foam_thickness = *thickness,
                "bottom" => configuration.bottom_thickness = *thickness,
                _ => process_mut(configuration, part_id)?.thickness = *thickness,
            }
            changed.push(part_id.clone());
        }
        MechanicalChange::SetStabilizerKind(stabilizer) => {
            if !stabilizer_target_exists(document, configuration, board_id, &stabilizer.part_id) {
                return Err("The selected wide key no longer needs a stabilizer.".into());
            }
            let values = configuration.stabilizers.get_or_insert_with(Vec::new);
            upsert_item(values, stabilizer.clone(), |entry| &entry.part_id);
            changed.push(stabilizer.part_id.clone());
        }
        _ => return Ok(None),
    }
    Ok(Some(()))
}

fn try_apply_part_mounting(
    configuration: &mut MechanicalConfiguration,
    change: &MechanicalChange,
    document: &mut ProjectDoc,
    board_id: &str,
    changed: &mut Vec<String>,
) -> Result<Option<()>, String> {
    match change {
        MechanicalChange::SetAutoPortEnabled { part_id, enabled } => {
            if !crate::mechanical::ports::auto_port_candidates(document, board_id)
                .any(|(part, _)| part.id == *part_id)
            {
                return Err("The selected automatic port is no longer available.".into());
            }
            let disabled = &mut configuration.disabled_auto_ports;
            if *enabled {
                disabled.retain(|id| id != part_id);
            } else if !disabled.contains(part_id) {
                disabled.push(part_id.clone());
                disabled.sort();
            }
        }
        MechanicalChange::SetPartSocket { part_id, socket } => {
            if let Some(socket) = socket {
                socket.validate()?;
            }
            let part = board_part_mut(document, board_id, part_id)?;
            if part.socket_kind() != *socket {
                part.set_socket_kind(*socket);
                changed.push(part_id.clone());
            }
        }
        MechanicalChange::SetPartStackedOn {
            part_id,
            stacked_on,
        } => {
            if let Some(spec) = stacked_on {
                spec.validate()?;
                validate_part_stacking(document, board_id, part_id, spec)?;
            }
            let part = board_part_mut(document, board_id, part_id)?;
            if part.stacked_on() != *stacked_on {
                part.set_stacked_on(stacked_on.clone());
                changed.push(part_id.clone());
            }
        }
        _ => return Ok(None),
    }
    Ok(Some(()))
}

fn validate_part_stacking(
    document: &ProjectDoc,
    board_id: &str,
    part_id: &str,
    spec: &PartStackSpec,
) -> Result<(), String> {
    if spec.parent_part_id == part_id {
        return Err("A part cannot be stacked on itself.".into());
    }
    let parent_member = document.boards.iter().any(|board| {
        board.id == board_id && board.part_ids.iter().any(|id| id == &spec.parent_part_id)
    });
    let Some(parent) = document
        .parts
        .iter()
        .find(|part| part.id == spec.parent_part_id)
    else {
        return Err("The selected parent part is no longer on this board.".into());
    };
    if !parent_member {
        return Err("The selected parent part is no longer on this board.".into());
    }
    let parent_def = document
        .definitions
        .iter()
        .find(|def| def.id == parent.definition_id);
    if !parent_def.is_some_and(|def| {
        crate::mechanical::clearance::nominal_part_height_mm(parent, def).is_some()
    }) {
        return Err("The selected parent part has no nominal height to stack onto.".into());
    }
    let child = document.parts.iter().find(|part| part.id == part_id);
    let child_def = child.and_then(|c| {
        document
            .definitions
            .iter()
            .find(|def| def.id == c.definition_id)
    });
    if let (Some(child), Some(child_def), Some(parent_def)) = (child, child_def, parent_def)
        && crate::mechanical::keepouts::component_band(child, child_def)
            != crate::mechanical::keepouts::component_band(parent, parent_def)
    {
        return Err(
            "A part cannot be stacked on a parent mounted on the opposite PCB face.".into(),
        );
    }
    if stack_reaches(document, &spec.parent_part_id, part_id) {
        return Err("Stacking these parts would create a mounting cycle.".into());
    }
    Ok(())
}

/// The board member a part-mounting change addresses, or an error when the
/// part is missing from the board membership or the document.
fn board_part_mut<'a>(
    document: &'a mut ProjectDoc,
    board_id: &str,
    part_id: &str,
) -> Result<&'a mut Part, String> {
    let member = document
        .boards
        .iter()
        .any(|board| board.id == board_id && board.part_ids.iter().any(|id| id == part_id));
    if !member {
        return Err("The selected part is no longer on this board.".into());
    }
    document
        .parts
        .iter_mut()
        .find(|part| part.id == part_id)
        .ok_or_else(|| "The selected part is no longer available.".into())
}

/// Whether following `stacked_on` links from `from` reaches `target`.
fn stack_reaches(document: &ProjectDoc, from: &str, target: &str) -> bool {
    let mut visited = BTreeSet::new();
    let mut cursor = from.to_string();
    loop {
        if cursor == target {
            return true;
        }
        if !visited.insert(cursor.clone()) {
            return false;
        }
        let Some(next) = document
            .parts
            .iter()
            .find(|part| part.id == cursor)
            .and_then(|part| part.stacked_on())
            .map(|spec| spec.parent_part_id)
        else {
            return false;
        };
        cursor = next;
    }
}

fn is_gasket_tab_definition(definition: &PartDefinition) -> bool {
    !definition.mounting_tabs.is_empty()
        || definition
            .generator
            .as_ref()
            .is_some_and(|generator| generator.source == "boardstudio/gasket_tab")
}

/// Locked-In Decision #3: switching a board to a floating-PCB gasket mounts
/// editable `BoardStudio:GasketTab` parts (`SimpleRounded` defaults) along
/// opposing perimeter edges of each physical half, avoiding switches, ports,
/// and MCUs, and adds the catalogue definition when absent. The parts are
/// ordinary board members, so they stay editable and removable afterwards.
/// Boards that already carry tab parts keep their authored placements
/// untouched; boards without a usable outline place nothing (the compiler's
/// synthesis still resolves them).
fn auto_place_gasket_tabs(
    document: &mut ProjectDoc,
    board_contours: &[BoardContours],
    board_id: &str,
    changed: &mut Vec<String>,
) -> Result<(), String> {
    let Some(board_index) = document
        .boards
        .iter()
        .position(|board| board.id == board_id)
    else {
        return Ok(());
    };
    let has_tabs = document.parts.iter().any(|part| {
        document.boards[board_index].part_ids.contains(&part.id)
            && document.definitions.iter().any(|definition| {
                definition.id == part.definition_id && is_gasket_tab_definition(definition)
            })
    });
    if has_tabs {
        return Ok(());
    }
    let (contours, _) =
        crate::mechanical::inputs::case_contours(document, board_contours, board_id);
    let rings = outer_rings(&contours);
    if rings.is_empty() {
        return Ok(());
    }
    // Obstacle boxes around board parts (switches, ports, MCUs) in world XY.
    let obstacles: Vec<(Vec2, Vec2)> = document.boards[board_index]
        .part_ids
        .clone()
        .into_iter()
        .filter_map(|part_id| {
            let part = document.parts.iter().find(|part| part.id == part_id)?;
            if part.is_visual_only() {
                return None;
            }
            let definition = document
                .definitions
                .iter()
                .find(|definition| definition.id == part.definition_id);
            let pose = crate::matrix::layout::evaluated_part_pose(document, part);
            let margin = 1.;
            if let Some(size) = part
                .keycap
                .or_else(|| definition.and_then(|definition| definition.keycap))
            {
                let half = size.x.max(size.y) / 2. + margin;
                return Some((
                    Vec2 {
                        x: pose.at.x - half,
                        y: pose.at.y - half,
                    },
                    Vec2 {
                        x: pose.at.x + half,
                        y: pose.at.y + half,
                    },
                ));
            }
            if let Some(courtyard) = definition
                .map(|definition| &definition.courtyard)
                .filter(|courtyard| !courtyard.is_empty())
            {
                let mut min = Vec2 {
                    x: f64::INFINITY,
                    y: f64::INFINITY,
                };
                let mut max = Vec2 {
                    x: f64::NEG_INFINITY,
                    y: f64::NEG_INFINITY,
                };
                for point in courtyard.iter() {
                    let world = crate::geometry::part_to_world(*point, &pose, part.side.clone());
                    min.x = min.x.min(world.x);
                    min.y = min.y.min(world.y);
                    max.x = max.x.max(world.x);
                    max.y = max.y.max(world.y);
                }
                return Some((
                    Vec2 {
                        x: min.x - margin,
                        y: min.y - margin,
                    },
                    Vec2 {
                        x: max.x + margin,
                        y: max.y + margin,
                    },
                ));
            }
            let half = 4. + margin;
            Some((
                Vec2 {
                    x: pose.at.x - half,
                    y: pose.at.y - half,
                },
                Vec2 {
                    x: pose.at.x + half,
                    y: pose.at.y + half,
                },
            ))
        })
        .collect();
    let sites = canonical_tab_sites(&rings, &|solid| {
        let mut min = Vec2 {
            x: f64::INFINITY,
            y: f64::INFINITY,
        };
        let mut max = Vec2 {
            x: f64::NEG_INFINITY,
            y: f64::NEG_INFINITY,
        };
        for point in solid {
            min.x = min.x.min(point.x);
            min.y = min.y.min(point.y);
            max.x = max.x.max(point.x);
            max.y = max.y.max(point.y);
        }
        !obstacles.iter().any(|(omin, omax)| {
            min.x < omax.x && max.x > omin.x && min.y < omax.y && max.y > omin.y
        })
    });
    if sites.is_empty() {
        return Ok(());
    }
    let definition_id = match document
        .definitions
        .iter()
        .find(|definition| is_gasket_tab_definition(definition))
    {
        Some(existing) => existing.id.clone(),
        None => {
            let entry = crate::generators::catalogue()
                .map_err(|message| format!("Cannot auto-place gasket tabs: {message}"))?
                .into_iter()
                .find(|entry| {
                    entry
                        .generator
                        .as_ref()
                        .is_some_and(|generator| generator.source == "boardstudio/gasket_tab")
                })
                .ok_or_else(|| {
                    "Cannot auto-place gasket tabs: the boardstudio/gasket_tab generator is unavailable."
                        .to_string()
                })?;
            let normalized = crate::generators::normalize_definition(entry)
                .map_err(|message| format!("Cannot auto-place gasket tabs: {message}"))?;
            let id = normalized.id.clone();
            document.definitions.push(normalized);
            changed.push(id.clone());
            id
        }
    };
    let mut taken_ids: BTreeSet<String> =
        document.parts.iter().map(|part| part.id.clone()).collect();
    let mut taken_refs: BTreeSet<String> = document
        .parts
        .iter()
        .map(|part| part.reference.clone())
        .collect();
    let mut counter = 1u32;
    for (_, site) in sites {
        let (id, reference) = loop {
            let id = format!("gasket-tab/{counter}");
            let reference = format!("GT{counter}");
            counter += 1;
            if !taken_ids.contains(&id) && !taken_refs.contains(&reference) {
                break (id, reference);
            }
        };
        taken_ids.insert(id.clone());
        taken_refs.insert(reference.clone());
        // Footprint-local +Y (tab outward) must map to the site outward:
        // `part_to_world` sends (0, 1) to (-sin θ, cos θ).
        let rotation = (-site.outward.x)
            .atan2(site.outward.y)
            .to_degrees()
            .rem_euclid(360.);
        document.parts.push(Part {
            id: id.clone(),
            definition_id: definition_id.clone(),
            reference,
            pose: Pose2 {
                at: site.at,
                rotation,
            },
            side: Side::Front,
            anchor: None,
            locked: None,
            keycap: None,
            outline: None,
            properties: None,
            generator_parameters: None,
        });
        document.boards[board_index].part_ids.push(id.clone());
        changed.push(id);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mechanical::change::{MechanicalEdit, MechanicalTarget};
    use crate::test_support::{board, configuration, definition, part_at, rectangle};

    fn untabbed_split() -> (ProjectDoc, Vec<BoardContours>) {
        let mut switch = definition("switch", "switch", None);
        switch.keycap = Some(Vec2 { x: 18.0, y: 18.0 });
        let mut doc = ProjectDoc::empty("doc", "Fixture");
        doc.boards
            .push(board("board", vec!["a".into(), "b".into()], 1.6));
        doc.parts = vec![
            part_at("a", "switch", 30.0, 20.0),
            part_at("b", "switch", 100.0, 20.0),
        ];
        doc.definitions = vec![switch];
        doc.mechanical = Some(configuration("board"));
        let contours = vec![BoardContours {
            board_id: "board".into(),
            contours: vec![
                rectangle(0.0, 0.0, 60.0, 40.0),
                rectangle(70.0, 0.0, 130.0, 40.0),
            ],
        }];
        (doc, contours)
    }

    fn switch_to_carrier(
        doc: &mut ProjectDoc,
        contours: &[BoardContours],
        carrier: GasketCarrier,
    ) -> Vec<String> {
        crate::mechanical::edit::apply(
            doc,
            contours,
            &MechanicalEdit {
                target: MechanicalTarget::Board {
                    board_id: "board".into(),
                },
                change: MechanicalChange::SetArchitecture(Some(EnclosureArchitecture::Gasket {
                    style: GasketStyle::PoronStrip,
                    carrier,
                    plate_mode: PlateMode::Plated,
                    compression: None,
                    closure: None,
                    two_piece: None,
                })),
                mounting_hole: None,
            },
        )
        .unwrap()
    }

    fn tab_parts(doc: &ProjectDoc) -> Vec<&Part> {
        doc.parts
            .iter()
            .filter(|part| part.id.starts_with("gasket-tab/"))
            .collect()
    }

    #[test]
    fn switching_to_floating_pcb_gasket_auto_places_tabs_on_each_half() {
        let (mut doc, contours) = untabbed_split();
        let changed = switch_to_carrier(&mut doc, &contours, GasketCarrier::Pcb);
        // Four canonical tabs per physical half, all reported as changed.
        let tabs = tab_parts(&doc);
        assert_eq!(tabs.len(), 8);
        for tab in &tabs {
            assert!(changed.contains(&tab.id), "changed reports {}", tab.id);
            assert!(doc.boards[0].part_ids.contains(&tab.id));
        }
        let left = tabs.iter().filter(|tab| tab.pose.at.x < 65.).count();
        let right = tabs.len() - left;
        assert_eq!((left, right), (4, 4));
        // The catalogue definition arrives with the first placement.
        let definition = doc
            .definitions
            .iter()
            .find(|definition| is_gasket_tab_definition(definition))
            .unwrap();
        assert!(changed.contains(&definition.id));
        assert_eq!(
            definition
                .generator
                .as_ref()
                .map(|generator| generator.source.as_str()),
            Some("boardstudio/gasket_tab")
        );
        // Tabs sit on board edges pointing outward.
        for tab in &tabs {
            let on_edge = [0., 40.]
                .iter()
                .any(|edge| (tab.pose.at.y - edge).abs() < 1e-9)
                || [0., 60., 70., 130.].iter().any(|edge| {
                    (tab.pose.at.x - edge).abs() < 1e-9 && tab.pose.at.y > 0. && tab.pose.at.y < 40.
                });
            assert!(on_edge, "tab {} sits on an edge", tab.id);
        }
        // Switching away and back never duplicates authored placements.
        switch_to_carrier(&mut doc, &contours, GasketCarrier::Plate);
        assert_eq!(tab_parts(&doc).len(), 8);
        let definitions = doc.definitions.len();
        switch_to_carrier(&mut doc, &contours, GasketCarrier::Pcb);
        assert_eq!(tab_parts(&doc).len(), 8);
        assert_eq!(doc.definitions.len(), definitions);
    }

    #[test]
    fn other_architectures_do_not_auto_place_tabs() {
        let (mut doc, contours) = untabbed_split();
        switch_to_carrier(&mut doc, &contours, GasketCarrier::Plate);
        assert!(tab_parts(&doc).is_empty());
        assert!(
            !doc.definitions.iter().any(is_gasket_tab_definition),
            "no definition without a floating-PCB switch"
        );
    }
}
