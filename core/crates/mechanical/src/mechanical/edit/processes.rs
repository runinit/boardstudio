//! Layer process normalization, material options and configuration accessors.

use super::super::change::MechanicalChange;
use super::super::{
    inferred_switch_family, is_switch_position, material_is_valid, normalize_process_profile,
};
use super::validation::find_item_mut;
use crate::model::*;

pub(super) fn normalize_processes(
    configuration: &mut MechanicalConfiguration,
    change: &MechanicalChange,
) {
    let processes = configuration.part_processes.get_or_insert_with(Vec::new);
    processes.retain(|process| is_process_target(&process.part_id));
    let top_level_method_change = matches!(change, MechanicalChange::SetMethod(_))
        || matches!(
            change,
            MechanicalChange::SetProcessMethod { part_id, .. } if part_id == "plate"
        );
    for process in processes.iter_mut() {
        let is_standard = matches!(
            process.part_id.as_str(),
            "plate" | "plate-foam" | "bottom-foam" | "bottom"
        );
        let is_foam = process.part_id.ends_with("foam");
        let method = if is_foam {
            PlateMethod::CutSheet
        } else if process.part_id == "plate" || (top_level_method_change && is_standard) {
            configuration.method.clone()
        } else {
            process.method.clone()
        };
        let method_changed =
            method != process.method || (top_level_method_change && is_standard && !is_foam);
        let valid_material = material_is_valid(&process.part_id, &method, &process.material);
        if is_standard {
            if method_changed || !valid_material {
                process.material =
                    crate::mechanical::default_material(&process.part_id, &method).into();
            }
            process.method = method;
            process.thickness = match process.part_id.as_str() {
                "plate" => configuration.plate_thickness,
                "plate-foam" => configuration.plate_foam_thickness,
                "bottom-foam" => configuration.bottom_foam_thickness,
                "bottom" => configuration.bottom_thickness,
                _ => process.thickness,
            };
        }
        normalize_process_profile(process);
    }
    if top_level_method_change
        || matches!(change, MechanicalChange::SetMount(MechanicalMount::Gasket))
        || matches!(
            change,
            MechanicalChange::SetManufacturingPreset { part_id, .. }
            | MechanicalChange::SetProcessMethod { part_id, .. }
            | MechanicalChange::SetProcessMaterial { part_id, .. }
            | MechanicalChange::RemoveProcessOverride { part_id }
                if matches!(part_id.as_str(), "plate" | "top-case")
        )
    {
        crate::mechanical::gasket::reconcile_installation(configuration);
    }
}

pub(super) fn is_process_target(part_id: &str) -> bool {
    crate::mechanical::rules::is_mechanical_process_target(part_id)
}

pub(super) fn process_default_thickness(
    configuration: &MechanicalConfiguration,
    part_id: &str,
) -> f64 {
    match part_id {
        "plate" => configuration.plate_thickness,
        "plate-foam" => configuration.plate_foam_thickness,
        "bottom-foam" => configuration.bottom_foam_thickness,
        "bottom" => configuration.bottom_thickness,
        _ => configuration.plate_thickness,
    }
}

pub(super) fn process_mut<'a>(
    configuration: &'a mut MechanicalConfiguration,
    part_id: &str,
) -> Result<&'a mut MechanicalPartProcess, String> {
    if !is_process_target(part_id) {
        return Err("The selected Case part is no longer available.".into());
    }
    configuration
        .part_processes
        .as_mut()
        .and_then(|processes| {
            processes
                .iter_mut()
                .find(|process| process.part_id == part_id)
        })
        .ok_or_else(|| "The selected process override is no longer available.".to_owned())
}

pub(super) fn stabilizer_target_exists(
    document: &ProjectDoc,
    configuration: &MechanicalConfiguration,
    board_id: &str,
    part_id: &str,
) -> bool {
    crate::mechanical::rules::mx_stabilizer_candidates(document, board_id, Some(configuration))
        .iter()
        .any(|candidate| candidate.part_id == part_id)
}

pub(super) fn profile_family(
    configuration: &MechanicalConfiguration,
) -> Option<MechanicalSwitchFamily> {
    let mut families = configuration
        .profiles
        .iter()
        .filter_map(|profile| profile.switch_family);
    let first = families.next()?;
    families.all(|family| family == first).then_some(first)
}

pub(super) fn initial_switch_family(
    document: &ProjectDoc,
    board_id: &str,
) -> Option<MechanicalSwitchFamily> {
    let board = document.boards.iter().find(|board| board.id == board_id)?;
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
    let first = candidates.next()?;
    candidates
        .all(|family| {
            crate::mechanical::mounting_datum(family) == crate::mechanical::mounting_datum(first)
        })
        .then_some(first)
}

pub(super) fn critical_fit_mut<'a>(
    configuration: &'a mut MechanicalConfiguration,
    fit_id: &str,
) -> Result<&'a mut MechanicalCriticalFit, String> {
    find_item_mut(
        configuration
            .critical_fits
            .as_deref_mut()
            .unwrap_or_default(),
        |entry| entry.id == fit_id,
        "The selected critical fit is no longer available.",
    )
}

pub(super) fn hardware_mut<'a>(
    configuration: &'a mut MechanicalConfiguration,
    hardware_id: &str,
) -> Result<&'a mut MechanicalHardwareSpecification, String> {
    find_item_mut(
        configuration.hardware.as_deref_mut().unwrap_or_default(),
        |entry| entry.id == hardware_id,
        "The selected hardware entry is no longer available.",
    )
}

pub(super) fn resize_closure_insert(
    hardware: &mut InternalClosureHardware,
    id: &str,
) -> Result<(), String> {
    let preset = crate::mechanical::rules::closure_insert_preset(id)
        .ok_or_else(|| "The selected insert preset is unavailable.".to_owned())?;
    hardware.id = format!("custom-{id}");
    hardware.thread = format!("M{} × {}", preset.thread_diameter, preset.pitch);
    hardware.thread_diameter = preset.thread_diameter;
    hardware.pitch = preset.pitch;
    hardware.insert_length = preset.insert_length;
    hardware.insert_diameter = preset.insert_diameter;
    hardware.seat_diameter = preset.insert_diameter - 0.4;
    hardware.seat_lead_diameter = preset.insert_diameter - 0.2;
    hardware.seat_depth = preset.insert_length + hardware.bottoming_clearance;
    // A shorter insert must not strand the thread start past the insert end
    // or the lead-in at/below the seat floor: clamp both so `engagement > 0`
    // and `seat_lead_depth < seat_depth` remain valid.
    if !hardware.thread_start.is_finite() || hardware.thread_start < 0.0 {
        hardware.thread_start = 0.0;
    }
    let max_thread_start = (preset.insert_length - 0.5).max(0.0);
    hardware.thread_start = hardware.thread_start.min(max_thread_start);
    hardware.engagement =
        (preset.insert_length - 0.5).min(preset.insert_length - hardware.thread_start);
    if !hardware.seat_lead_depth.is_finite() || hardware.seat_lead_depth <= 0.0 {
        hardware.seat_lead_depth = 0.25;
    }
    let max_lead_depth = (hardware.seat_depth - 0.05).max(0.05);
    hardware.seat_lead_depth = hardware.seat_lead_depth.min(max_lead_depth);
    hardware.hole_diameter = preset.thread_diameter + 0.2;
    hardware.head_diameter = preset.thread_diameter * 2.0;
    hardware.head_height = preset.thread_diameter / 2.0;
    Ok(())
}
