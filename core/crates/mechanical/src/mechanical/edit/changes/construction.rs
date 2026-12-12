//! Case-body construction, battery, process and profile-engagement changes.
use super::super::gasket_tabs::{auto_place_gasket_tabs, remove_auto_placed_gasket_tabs};
use super::super::processes::{
    is_process_target, process_default_thickness, process_mut, stabilizer_target_exists,
};
use super::super::validation::{
    coordinate_is_valid, set_dimension, upsert_item, validate_dimension,
};
use crate::mechanical::inputs::fit_battery;
use crate::mechanical::part_geometry::{resized_battery_exit, rotated_battery_exit};
use crate::mechanical::placement::BatteryFit;
use crate::mechanical::profiles::material_is_valid;
use crate::model::*;
use boardstudio_model::mechanical::change::{
    BatteryChange, MechanicalChange, MechanicalTarget, PartMountingChange, ProcessChange,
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
        MechanicalChange::Battery(BatteryChange::SetEnabled(enabled)) => {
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
                configuration.battery = Some(battery);
            } else {
                if configuration.battery.is_none() {
                    return Err("There is no battery envelope to remove.".into());
                }
                configuration.battery = None;
            }
        }
        MechanicalChange::Battery(BatteryChange::SetPreset(preset)) => {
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
                    preferred_angle_deg: Some(battery.angle_deg),
                    recess_in_wedge: battery.recess_in_wedge,
                    follow_underside: battery.follow_underside,
                };
                let recess_in_wedge = battery.recess_in_wedge;
                let follow_underside = battery.follow_underside;
                // A size that fits nowhere stays where it was, resized in place, so
                // the user can still drag it; resolution reports the conflict.
                battery = fit_battery(document, board_contours, target, configuration, &fit)?
                    .map(|fitted| MechanicalBattery {
                        recess_in_wedge,
                        follow_underside,
                        ..fitted
                    })
                    .unwrap_or_else(|| MechanicalBattery {
                        cable_exit: resized_battery_exit(&battery, preset.size),
                        size: preset.size,
                        ..battery
                    });
            }
            battery.preset = preset.clone();
            configuration.battery = Some(battery);
        }
        MechanicalChange::Battery(BatteryChange::SetPlacement {
            at,
            cable_exit,
            angle_deg,
        }) => {
            for value in [at.x, at.y, cable_exit.x, cable_exit.y] {
                if !coordinate_is_valid(value) {
                    return Err("Battery positions must be finite and within ±1,000,000 mm.".into());
                }
            }
            if let Some(angle) = angle_deg
                && !(-360.0..=360.0).contains(angle)
            {
                return Err(
                    "Battery angle must be finite and between -360 and 360 degrees.".into(),
                );
            }
            let battery = configuration
                .battery
                .as_mut()
                .ok_or("The battery envelope was removed before this move.")?;
            battery.at = *at;
            battery.cable_exit = *cable_exit;
            if let Some(angle) = angle_deg {
                battery.angle_deg = boardstudio_model::model::normalize_battery_angle_deg(*angle);
            }
        }
        MechanicalChange::Battery(BatteryChange::SetRecessInWedge(recess_in_wedge)) => {
            let battery = configuration
                .battery
                .as_mut()
                .ok_or("Add a battery envelope before changing its wedge recess.")?;
            battery.recess_in_wedge = *recess_in_wedge;
        }
        MechanicalChange::Battery(BatteryChange::SetFollowUnderside(follow_underside)) => {
            let mut battery = configuration
                .battery
                .clone()
                .ok_or("Add a battery envelope before changing its sloped bay setting.")?;
            battery.follow_underside = *follow_underside;
            if *follow_underside
                && let Some(sloped) = crate::mechanical::part_geometry::sloped_plane_for_battery(
                    configuration,
                    &battery,
                )
            {
                let contours = crate::mechanical::inputs::effective_document_with_contours(
                    document,
                    target,
                    board_contours,
                )
                .map(|(_, contours)| contours)?;
                let envelope = crate::mechanical::part_geometry::effective_battery_keepout(
                    &battery,
                    Some(&sloped),
                    configuration.clearance,
                );
                let fits_here = crate::geometry2d::polygon_within_contours(&envelope, &contours)
                    && crate::geometry2d::inside_outline(battery.cable_exit, &contours);
                if !fits_here {
                    let fit = BatteryFit {
                        size: battery.size,
                        cable_width: battery.cable_width,
                        near: Some(battery.at),
                        preferred_angle_deg: Some(battery.angle_deg),
                        recess_in_wedge: battery.recess_in_wedge,
                        follow_underside: true,
                    };
                    if let Some(nudged) =
                        fit_battery(document, board_contours, target, configuration, &fit)?
                    {
                        battery = MechanicalBattery {
                            preset: battery.preset,
                            recess_in_wedge: battery.recess_in_wedge,
                            follow_underside: true,
                            ..nudged
                        };
                    }
                }
            }
            configuration.battery = Some(battery);
        }
        MechanicalChange::Battery(BatteryChange::SetSize(size)) => {
            for value in [size.x, size.y, size.z] {
                if !value.is_finite() || value < 0.1 {
                    return Err(
                        "Battery dimensions and cable width must be at least 0.1 mm.".into(),
                    );
                }
            }
            let battery = configuration
                .battery
                .as_mut()
                .ok_or("The battery envelope was removed before this field update.")?;
            // A resized cell becomes a custom size and keeps its exit on the same edge.
            battery.cable_exit = resized_battery_exit(battery, *size);
            battery.size = *size;
            battery.preset = None;
        }
        MechanicalChange::Battery(BatteryChange::SetCableWidth(width)) => {
            if !width.is_finite() || *width < 0.1 {
                return Err("Battery dimensions and cable width must be at least 0.1 mm.".into());
            }
            let battery = configuration
                .battery
                .as_mut()
                .ok_or("The battery envelope was removed before this field update.")?;
            battery.cable_width = Some(*width);
        }
        MechanicalChange::Battery(BatteryChange::SetPosition(at)) => {
            for value in [at.x, at.y] {
                if !coordinate_is_valid(value) {
                    return Err(
                        "Battery positions and cable exits must be finite and within ±1,000,000 mm."
                            .into(),
                    );
                }
            }
            let battery = configuration
                .battery
                .as_mut()
                .ok_or("The battery envelope was removed before this field update.")?;
            // Moving the cell carries its cable exit along.
            battery.cable_exit.x += at.x - battery.at.x;
            battery.cable_exit.y += at.y - battery.at.y;
            battery.at = *at;
        }
        MechanicalChange::Battery(BatteryChange::SetCableExit(cable_exit)) => {
            for value in [cable_exit.x, cable_exit.y] {
                if !coordinate_is_valid(value) {
                    return Err(
                        "Battery positions and cable exits must be finite and within ±1,000,000 mm."
                            .into(),
                    );
                }
            }
            let battery = configuration
                .battery
                .as_mut()
                .ok_or("The battery envelope was removed before this field update.")?;
            battery.cable_exit = *cable_exit;
        }
        MechanicalChange::Battery(BatteryChange::SetAngle(angle)) => {
            if !angle.is_finite() || !(-360.0..=360.0).contains(angle) {
                return Err(
                    "Battery angle must be finite and between -360 and 360 degrees.".into(),
                );
            }
            let battery = configuration
                .battery
                .as_mut()
                .ok_or("The battery envelope was removed before this field update.")?;
            // Rotating the cell carries its cable exit around the cell's own origin.
            let next = boardstudio_model::model::normalize_battery_angle_deg(*angle);
            battery.cable_exit = rotated_battery_exit(battery, next);
            battery.angle_deg = next;
        }
        MechanicalChange::Battery(BatteryChange::AutoPlace) => {
            let battery = configuration
                .battery
                .clone()
                .ok_or("Add a battery envelope before auto-placing it.")?;
            let fit = BatteryFit {
                size: battery.size,
                cable_width: battery.cable_width,
                near: None,
                preferred_angle_deg: None,
                recess_in_wedge: battery.recess_in_wedge,
                follow_underside: battery.follow_underside,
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
                recess_in_wedge: battery.recess_in_wedge,
                follow_underside: battery.follow_underside,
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
        MechanicalChange::SetArchitecture(architecture) => {
            let mut architecture = architecture.clone();
            // A screw-length change that drops the stored fixed length clears
            // it (the retired per-field setter did the same); a fixed length
            // newly introduced outside the offered set still fails validation.
            if let (
                EnclosureArchitecture::Gasket {
                    closure:
                        CaseClosureSpec::Screws {
                            hardware: stored, ..
                        },
                    ..
                },
                EnclosureArchitecture::Gasket {
                    closure: CaseClosureSpec::Screws { hardware: next, .. },
                    ..
                },
            ) = (&configuration.architecture, &mut architecture)
                && next.fixed_length.is_some()
                && next.fixed_length == stored.fixed_length
                && !next
                    .screw_lengths
                    .iter()
                    .any(|length| Some(*length) == next.fixed_length)
            {
                next.fixed_length = None;
            }
            let architecture = &architecture;
            architecture.validate()?;
            let was_pcb_tabs = configuration.architecture.uses_pcb_gasket_tabs();
            if configuration.architecture.is_gasket() && !architecture.is_gasket() {
                super::mounts::cleanup_gasket_state(configuration);
            }
            configuration.architecture = architecture.clone();
            // Decision 1: leaving the PCB gasket carrier removes the
            // auto-placed tabs in this same edit (one Undo step restores
            // them); hand-placed and promoted tabs are never removed.
            if was_pcb_tabs && !architecture.uses_pcb_gasket_tabs() {
                remove_auto_placed_gasket_tabs(document, board_id, changed);
            }
            if matches!(
                architecture,
                EnclosureArchitecture::Gasket {
                    carrier: GasketCarrier::Pcb,
                    ..
                }
            ) {
                auto_place_gasket_tabs(document, configuration, board_contours, board_id, changed)?;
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
        MechanicalChange::Process(ProcessChange::AddOverride { part_id }) => {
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
        MechanicalChange::Process(ProcessChange::RemoveOverride { part_id }) => {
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
        MechanicalChange::Process(ProcessChange::SetMethod { part_id, method }) => {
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
        MechanicalChange::Process(ProcessChange::SetMaterial { part_id, material }) => {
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
        MechanicalChange::Process(ProcessChange::SetPreset { part_id, profile }) => {
            if !is_process_target(part_id) || part_id.ends_with("foam") {
                return Err(
                    "The selected manufacturing preset is not available for this part.".into(),
                );
            }
            let method = profile.method();
            let thickness = process_default_thickness(configuration, part_id);
            let processes = configuration.part_processes.get_or_insert_with(Vec::new);
            let existing = processes.iter().find(|process| process.part_id == *part_id);
            let thickness = existing
                .and_then(|process| process.thickness)
                .unwrap_or(thickness);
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
                    thickness: Some(thickness),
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
        MechanicalChange::Process(ProcessChange::SetThickness { part_id, thickness }) => {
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
                _ => process_mut(configuration, part_id)?.thickness = Some(*thickness),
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
        MechanicalChange::PartMounting(PartMountingChange::SetAutoPortEnabled {
            part_id,
            enabled,
        }) => {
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
        MechanicalChange::PartMounting(PartMountingChange::SetSocket { part_id, socket }) => {
            if let Some(socket) = socket {
                socket.validate()?;
            }
            let part = board_part_mut(document, board_id, part_id)?;
            if part.socket_kind() != *socket {
                part.set_socket_kind(*socket);
                changed.push(part_id.clone());
            }
        }
        MechanicalChange::PartMounting(PartMountingChange::SetStackedOn {
            part_id,
            stacked_on,
        }) => {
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
