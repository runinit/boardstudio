//! Case-body construction, battery, process and profile-engagement changes.
use super::super::processes::{
    is_process_target, process_default_thickness, process_mut, stabilizer_target_exists,
};
use super::super::validation::{
    coordinate_is_valid, set_dimension, upsert_item, validate_dimension,
};
use crate::mechanical::gasket::shared::{
    AUTO_PLACED_GASKET_TAB_PROP, canonical_tab_part_id, canonical_tab_sites_for_board,
    is_auto_placed_gasket_tab, is_gasket_tab_definition, outer_rings, placed_tab_regions,
    region_id, same_board_mirror_rings,
};
use crate::mechanical::inputs::fit_battery;
use crate::mechanical::outline_prep::pcb_tab_obstacles;
use crate::mechanical::part_geometry::{resized_battery_exit, rotated_battery_exit};
use crate::mechanical::placement::BatteryFit;
use crate::mechanical::profiles::material_is_valid;
use crate::model::*;
use boardstudio_model::mechanical::change::{
    BatteryChange, MechanicalChange, MechanicalTarget, PartMountingChange, ProcessChange,
};
use boardstudio_model::mirrored_half::{MirrorDestination, MirrorOverride};
use std::collections::{BTreeMap, BTreeSet};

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
                    closure:
                        CaseClosureSpec::Screws {
                            hardware: next, ..
                        },
                    ..
                },
            ) = (&configuration.architecture, &mut architecture)
            {
                if next.fixed_length.is_some()
                    && next.fixed_length == stored.fixed_length
                    && !next
                        .screw_lengths
                        .iter()
                        .any(|length| Some(*length) == next.fixed_length)
                {
                    next.fixed_length = None;
                }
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

/// Whether `board_id` is the destination of a second-board mirror pair: such
/// boards are never authored directly; their geometry arrives via projection.
fn is_second_board_destination(document: &ProjectDoc, board_id: &str) -> bool {
    document.mirrored_pairs.iter().any(|pair| {
        matches!(
            &pair.destination,
            MirrorDestination::SecondBoard(id) if id == board_id
        )
    })
}

/// Ring indices on `board_id` whose tab roots belong to legacy/hand tabs:
/// placed tabs without the auto-placed mark. Probed on a clone with the auto
/// tabs removed so the shared region attribution stays the single authority.
fn hand_tab_regions(document: &ProjectDoc, board_id: &str, rings: &[Contour]) -> BTreeSet<usize> {
    let mut probe = document.clone();
    probe.parts.retain(|part| !is_auto_placed_gasket_tab(part));
    placed_tab_regions(&probe, board_id, rings)
}

/// Switching a board to a floating-PCB gasket mounts editable
/// `BoardStudio:GasketTab` parts (`SimpleRounded` defaults) at the shared
/// canonical sites of each untabbed source ring, and adds the catalogue
/// definition when absent. The parts are ordinary board members, so they stay
/// editable and removable afterwards; each carries the auto-placed mark, a
/// stable canonical id and an edge anchor (Decision 3).
///
/// Rings that already carry tab roots keep their authored placements
/// untouched; second-board destinations place nothing (their tabs arrive via
/// projection); boards without a usable outline place nothing (the compiler's
/// synthesis still resolves them).
///
/// Auto-placed tabs join the board and their owning source layout but stay
/// out of the `PartEnvelope`: they are edge features resolved by tab-outline
/// composition, and envelope membership would feed their own solid back into
/// the base edge their anchors follow.
fn auto_place_gasket_tabs(
    document: &mut ProjectDoc,
    configuration: &MechanicalConfiguration,
    board_contours: &[BoardContours],
    board_id: &str,
    changed: &mut Vec<String>,
) -> Result<(), String> {
    if is_second_board_destination(document, board_id) {
        return Ok(());
    }
    let Some(board_index) = document
        .boards
        .iter()
        .position(|board| board.id == board_id)
    else {
        return Ok(());
    };
    let (contours, _) =
        crate::mechanical::inputs::case_contours(document, board_contours, board_id);
    let rings = outer_rings(&contours);
    if rings.is_empty() {
        return Ok(());
    }
    // Per-region guard: tabbed rings keep their placements. Legacy guard: a
    // source ring whose destination already carries legacy/hand tabs stays
    // empty, so projection cannot double-place onto the hand tabs.
    let mut skipped = placed_tab_regions(document, board_id, &rings);
    let hand = hand_tab_regions(document, board_id, &rings);
    for (source, destination, _) in same_board_mirror_rings(document, board_id, &rings) {
        if !skipped.contains(&source) && hand.contains(&destination) {
            skipped.insert(source);
        }
    }
    // The compiler-identical obstacle snapshot: canonical sites nudge around
    // switches, components and port openings exactly like synthesis.
    let obstacles = pcb_tab_obstacles(document, configuration, &contours);
    let sites: Vec<(usize, crate::mechanical::gasket::shared::TabSite)> =
        canonical_tab_sites_for_board(document, board_id, &rings, &|solid| obstacles.clears(solid))
            .into_iter()
            .filter(|(region, _)| !skipped.contains(region))
            .collect();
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
    let projected = boardstudio_core_mirrored_half::project_document(document);
    let geometry = projected.geometry();
    let mut taken_ids: BTreeSet<String> =
        document.parts.iter().map(|part| part.id.clone()).collect();
    // Derived copies share their source reference, so the lowest free GT
    // number scans the projected document.
    let mut taken_gt: BTreeSet<u32> = geometry
        .parts
        .iter()
        .filter_map(|part| part.reference.strip_prefix("GT")?.parse::<u32>().ok())
        .collect();
    for (region_index, site) in sites {
        let region = region_id(document, board_id, &rings[region_index], region_index);
        let base = canonical_tab_part_id(&region, &site);
        let id = if !taken_ids.contains(&base) {
            base
        } else {
            let mut suffix = 2u32;
            loop {
                let candidate = format!("{base}-{suffix}");
                if !taken_ids.contains(&candidate) {
                    break candidate;
                }
                suffix += 1;
            }
        };
        taken_ids.insert(id.clone());
        let mut number = 1u32;
        while taken_gt.contains(&number) {
            number += 1;
        }
        taken_gt.insert(number);
        let reference = format!("GT{number}");
        // Footprint-local +Y (tab outward) must map to the site outward:
        // `part_to_world` sends (0, 1) to (-sin θ, cos θ).
        let rotation = (-site.outward.x)
            .atan2(site.outward.y)
            .to_degrees()
            .rem_euclid(360.);
        let board_pose = Pose2 {
            at: site.at,
            rotation,
        };
        // The owning source layout when the region names one on this board;
        // `outline-{i}` regions and layout-less boards stay board-only.
        let layout_id = document
            .layouts
            .iter()
            .find(|layout| layout.id == region && layout.board_id == board_id)
            .map(|layout| layout.id.clone());
        // Decision 3: each auto-placed tab anchors to its edge so outline,
        // gap and margin edits move it; a degenerate ring leaves it detached
        // (still auto-placed and removable).
        let anchor = crate::matrix::part_anchors::edge_anchor_on_rings(
            board_id,
            &region,
            &rings,
            site.at,
            Some(site.outward),
        )
        .map(|edge| PartAnchor {
            edge: Some(edge),
            ..Default::default()
        });
        document.boards[board_index].part_ids.push(id.clone());
        if let Some(layout_id) = &layout_id
            && let Some(layout) = document
                .layouts
                .iter_mut()
                .find(|layout| &layout.id == layout_id)
        {
            layout.part_ids.push(id.clone());
        }
        // Stable ids can re-place a previously omitted source: drop the stale
        // non-linking overrides (Local copies stay user-owned).
        for pair in &mut document.mirrored_pairs {
            pair.overrides.retain(|item| {
                item.source_id != id || matches!(item.state, MirrorOverride::Local(_))
            });
        }
        // Ticket 12: storage is half-frame on stored-gap pairs, so convert at
        // insertion. Rotations are frame-free.
        let stored = crate::matrix::layout::stored_part_pose(document, &id, board_pose);
        let mut properties = BTreeMap::new();
        properties.insert(
            AUTO_PLACED_GASKET_TAB_PROP.to_owned(),
            serde_json::Value::Bool(true),
        );
        document.parts.push(Part {
            id: id.clone(),
            definition_id: definition_id.clone(),
            reference,
            pose: stored,
            side: Side::Front,
            anchor,
            locked: None,
            keycap: None,
            outline: None,
            properties: Some(properties),
            generator_parameters: None,
        });
        changed.push(id);
    }
    Ok(())
}

/// Decision 1: removes every auto-placed gasket tab on `board_id` — document
/// parts, board and layout memberships, envelopes, constraints and non-`Local`
/// mirror overrides — and drops the gasket-tab definition when nothing
/// references it anymore. Hand-placed and promoted tabs are never removed;
/// `Local` mirror copies survive as user-owned tabs.
fn remove_auto_placed_gasket_tabs(
    document: &mut ProjectDoc,
    board_id: &str,
    changed: &mut Vec<String>,
) {
    let Some(board) = document.boards.iter().find(|board| board.id == board_id) else {
        return;
    };
    let members: BTreeSet<&str> = board.part_ids.iter().map(String::as_str).collect();
    let tab_definitions: BTreeSet<&str> = document
        .definitions
        .iter()
        .filter(|definition| is_gasket_tab_definition(definition))
        .map(|definition| definition.id.as_str())
        .collect();
    if tab_definitions.is_empty() {
        return;
    }
    let removed: Vec<(String, String)> = document
        .parts
        .iter()
        .filter(|part| {
            members.contains(part.id.as_str())
                && tab_definitions.contains(part.definition_id.as_str())
                && is_auto_placed_gasket_tab(part)
        })
        .map(|part| (part.id.clone(), part.definition_id.clone()))
        .collect();
    if removed.is_empty() {
        return;
    }
    let gone: BTreeSet<&str> = removed.iter().map(|(id, _)| id.as_str()).collect();
    document
        .parts
        .retain(|part| !gone.contains(part.id.as_str()));
    for board in &mut document.boards {
        board.part_ids.retain(|id| !gone.contains(id.as_str()));
    }
    for layout in &mut document.layouts {
        layout.part_ids.retain(|id| !gone.contains(id.as_str()));
    }
    for feature in &mut document.outline {
        if let OutlineFeature::PartEnvelope { part_ids, .. } = feature {
            part_ids.retain(|id| !gone.contains(id.as_str()));
        }
    }
    document.constraints.retain(|constraint| {
        !gone.contains(constraint.source()) && !gone.contains(constraint.target())
    });
    for pair in &mut document.mirrored_pairs {
        pair.overrides.retain(|item| {
            !gone.contains(item.source_id.as_str())
                || matches!(item.state, MirrorOverride::Local(_))
        });
    }
    let removed_definitions: BTreeSet<&str> = removed
        .iter()
        .map(|(_, definition_id)| definition_id.as_str())
        .collect();
    for definition_id in removed_definitions {
        let referenced = document
            .parts
            .iter()
            .any(|part| part.definition_id == definition_id)
            || document
                .mirrored_pairs
                .iter()
                .flat_map(|pair| &pair.overrides)
                .any(|item| {
                    matches!(&item.state, MirrorOverride::Local(part) if part.definition_id == definition_id)
                });
        if !referenced {
            document
                .definitions
                .retain(|definition| definition.id != definition_id);
            changed.push(definition_id.to_owned());
        }
    }
    let removed_ids: Vec<String> = removed.into_iter().map(|(id, _)| id).collect();
    changed.extend(
        boardstudio_core_kernel::outline_versions::prune_removed_sources(document, &removed_ids),
    );
    changed.extend(removed_ids);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mechanical::change::{MechanicalEdit, MechanicalTarget};
    use crate::test_support::{board, configuration, definition, part_at, rectangle};
    use boardstudio_model::mirrored_half::MirroredPair;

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

    /// The flat split with real outline features, for outline resolution.
    fn featured_split() -> (ProjectDoc, Vec<BoardContours>) {
        let (mut doc, contours) = untabbed_split();
        doc.outline = vec![
            OutlineFeature::Polygon {
                anchor_part_id: None,
                id: "left".into(),
                points: rectangle(0.0, 0.0, 60.0, 40.0).points,
                operation: Operation::Add,
            },
            OutlineFeature::Polygon {
                anchor_part_id: None,
                id: "right".into(),
                points: rectangle(70.0, 0.0, 130.0, 40.0).points,
                operation: Operation::Add,
            },
        ];
        doc.boards[0].outline_ids = vec!["left".into(), "right".into()];
        (doc, contours)
    }

    /// A mirrored split: `left`/`right` same-board layouts with a `right`
    /// pair reflecting about x = 65, plus outline features.
    fn mirrored_split() -> (ProjectDoc, Vec<BoardContours>) {
        let (mut doc, contours) = featured_split();
        doc.layouts = vec![
            Layout {
                id: "left".into(),
                name: "Left".into(),
                board_id: "board".into(),
                matrix_ids: vec![],
                part_ids: vec!["a".into()],
                mirror_link: None,
            },
            Layout {
                id: "right".into(),
                name: "Right".into(),
                board_id: "board".into(),
                matrix_ids: vec![],
                part_ids: vec![],
                mirror_link: None,
            },
        ];
        doc.mirrored_pairs.push(MirroredPair {
            id: "right".into(),
            source: MirrorDestination::SameBoardLayout("left".into()),
            destination: MirrorDestination::SameBoardLayout("right".into()),
            mapping: Pose2 {
                at: Vec2 { x: 130.0, y: 0.0 },
                rotation: 0.0,
            },
            overrides: vec![],
        });
        (doc, contours)
    }

    fn switch_board_to_carrier(
        doc: &mut ProjectDoc,
        contours: &[BoardContours],
        board_id: &str,
        carrier: GasketCarrier,
    ) -> Vec<String> {
        crate::mechanical::edit::apply(
            doc,
            contours,
            &MechanicalEdit {
                target: MechanicalTarget::Board {
                    board_id: board_id.into(),
                },
                change: MechanicalChange::SetArchitecture(EnclosureArchitecture::Gasket {
                    style: GasketStyle::PoronStrip,
                    carrier,
                    plate_mode: PlateMode::Plated,
                    compression: GasketCompressionSpec::poron_default(),
                    closure: CaseClosureSpec::default_screws(),
                    tuning: GasketTuningSpec::default(),
                    pad: GasketPadSpec::default(),
                    two_piece: None,
                }),
                mounting_hole: None,
            },
        )
        .unwrap()
    }

    fn switch_to_carrier(
        doc: &mut ProjectDoc,
        contours: &[BoardContours],
        carrier: GasketCarrier,
    ) -> Vec<String> {
        switch_board_to_carrier(doc, contours, "board", carrier)
    }

    fn tab_parts(doc: &ProjectDoc) -> Vec<&Part> {
        doc.parts
            .iter()
            .filter(|part| part.id.starts_with("gasket-tab/"))
            .collect()
    }

    /// All gasket-tab parts by definition, including hand-placed ids.
    fn all_tab_parts(doc: &ProjectDoc) -> Vec<&Part> {
        let ids: std::collections::BTreeSet<&str> = doc
            .definitions
            .iter()
            .filter(|definition| is_gasket_tab_definition(definition))
            .map(|definition| definition.id.as_str())
            .collect();
        doc.parts
            .iter()
            .filter(|part| ids.contains(part.definition_id.as_str()))
            .collect()
    }

    fn seed_tab_definition(doc: &mut ProjectDoc) {
        if doc.definitions.iter().any(is_gasket_tab_definition) {
            return;
        }
        let entry = crate::generators::catalogue()
            .unwrap()
            .into_iter()
            .find(|entry| {
                entry
                    .generator
                    .as_ref()
                    .is_some_and(|generator| generator.source == "boardstudio/gasket_tab")
            })
            .unwrap();
        let normalized = crate::generators::normalize_definition(entry).unwrap();
        doc.definitions.push(normalized);
    }

    fn tab_definition_id(doc: &ProjectDoc) -> String {
        doc.definitions
            .iter()
            .find(|definition| is_gasket_tab_definition(definition))
            .expect("gasket-tab definition")
            .id
            .clone()
    }

    /// A hand-placed tab (no auto mark): drops `changed` bookkeeping since the
    /// caller stages it directly.
    fn place_hand_tab(doc: &mut ProjectDoc, id: &str, reference: &str, x: f64, y: f64) {
        let definition_id = tab_definition_id(doc);
        doc.parts.push(Part {
            id: id.into(),
            definition_id,
            reference: reference.into(),
            pose: Pose2 {
                at: Vec2 { x, y },
                rotation: 180.0,
            },
            side: Side::Front,
            anchor: None,
            locked: None,
            keycap: None,
            outline: None,
            properties: None,
            generator_parameters: None,
        });
        doc.boards[0].part_ids.push(id.into());
    }

    #[test]
    fn switching_to_floating_pcb_gasket_auto_places_stable_marked_tabs() {
        let (mut doc, contours) = untabbed_split();
        let changed = switch_to_carrier(&mut doc, &contours, GasketCarrier::Pcb);
        // Four canonical tabs per physical half, all reported as changed.
        let tabs = tab_parts(&doc);
        assert_eq!(tabs.len(), 8);
        let mut ids: Vec<&str> = tabs.iter().map(|tab| tab.id.as_str()).collect();
        ids.sort();
        assert_eq!(
            ids,
            [
                "gasket-tab/outline-0/e0/f33",
                "gasket-tab/outline-0/e0/f67",
                "gasket-tab/outline-0/e1/f33",
                "gasket-tab/outline-0/e1/f67",
                "gasket-tab/outline-1/e0/f33",
                "gasket-tab/outline-1/e0/f67",
                "gasket-tab/outline-1/e1/f33",
                "gasket-tab/outline-1/e1/f67",
            ]
        );
        let mut references: Vec<&str> = tabs.iter().map(|tab| tab.reference.as_str()).collect();
        references.sort();
        assert_eq!(
            references,
            ["GT1", "GT2", "GT3", "GT4", "GT5", "GT6", "GT7", "GT8"]
        );
        for tab in &tabs {
            assert!(changed.contains(&tab.id), "changed reports {}", tab.id);
            assert!(doc.boards[0].part_ids.contains(&tab.id));
            assert!(is_auto_placed_gasket_tab(tab), "{} is marked auto", tab.id);
            let edge = tab
                .anchor
                .as_ref()
                .and_then(|anchor| anchor.edge.as_ref())
                .unwrap_or_else(|| panic!("{} carries an edge anchor", tab.id));
            assert_eq!(edge.board_id, "board");
            assert!(
                edge.region == "outline-0" || edge.region == "outline-1",
                "unexpected region {}",
                edge.region
            );
        }
        let left = tabs.iter().filter(|tab| tab.pose.at.x < 65.).count();
        assert_eq!((left, tabs.len() - left), (4, 4));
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
        // Auto-placed tabs stay out of the part envelope.
        for feature in &doc.outline {
            if let OutlineFeature::PartEnvelope { part_ids, .. } = feature {
                assert!(
                    part_ids.iter().all(|id| !id.starts_with("gasket-tab/")),
                    "auto tabs must not join the envelope"
                );
            }
        }
    }

    #[test]
    fn leaving_pcb_gasket_removes_auto_tabs_and_keeps_hand_and_promoted() {
        let (mut doc, contours) = untabbed_split();
        switch_to_carrier(&mut doc, &contours, GasketCarrier::Pcb);
        let placed: Vec<String> = tab_parts(&doc).iter().map(|tab| tab.id.clone()).collect();
        // A hand tab on ring 0 and a promoted (auto mark cleared) tab on ring 1.
        place_hand_tab(&mut doc, "hand-tab", "GT9", 30.0, 1.0);
        let promoted = placed
            .iter()
            .find(|id| id.contains("outline-1"))
            .unwrap()
            .clone();
        doc.parts
            .iter_mut()
            .find(|part| part.id == promoted)
            .unwrap()
            .properties
            .as_mut()
            .unwrap()
            .remove(AUTO_PLACED_GASKET_TAB_PROP);
        let changed = switch_to_carrier(&mut doc, &contours, GasketCarrier::Plate);
        let remaining = all_tab_parts(&doc);
        assert_eq!(remaining.len(), 2);
        assert!(remaining.iter().any(|tab| tab.id == "hand-tab"));
        assert!(remaining.iter().any(|tab| tab.id == promoted));
        for id in &placed {
            if *id != promoted {
                assert!(changed.contains(id), "changed reports removed {id}");
                assert!(!doc.boards[0].part_ids.contains(id));
                assert!(!doc.parts.iter().any(|part| &part.id == id));
            }
        }
        // The definition stays while survivors reference it.
        assert!(
            doc.definitions.iter().any(is_gasket_tab_definition),
            "definition stays for hand/promoted survivors"
        );
        // Re-entering Pcb fills no ring: both carry surviving tab roots.
        let refilled = switch_to_carrier(&mut doc, &contours, GasketCarrier::Pcb);
        assert_eq!(all_tab_parts(&doc).len(), 2);
        assert!(
            refilled.iter().all(|id| !id.starts_with("gasket-tab/")),
            "tabbed rings place nothing: {refilled:?}"
        );
    }

    #[test]
    fn full_removal_drops_the_definition_and_reentry_replaces_stable_ids() {
        let (mut doc, contours) = untabbed_split();
        switch_to_carrier(&mut doc, &contours, GasketCarrier::Pcb);
        let mut placed: Vec<String> = tab_parts(&doc).iter().map(|tab| tab.id.clone()).collect();
        placed.sort();
        let changed = switch_to_carrier(&mut doc, &contours, GasketCarrier::Plate);
        assert!(tab_parts(&doc).is_empty());
        for id in &placed {
            assert!(changed.contains(id), "changed reports removed {id}");
        }
        assert!(
            !doc.definitions.iter().any(is_gasket_tab_definition),
            "unreferenced definition drops with its tabs"
        );
        let definition_count = doc.definitions.len();
        let replaced = switch_to_carrier(&mut doc, &contours, GasketCarrier::Pcb);
        let mut again: Vec<String> = tab_parts(&doc).iter().map(|tab| tab.id.clone()).collect();
        again.sort();
        assert_eq!(again, placed, "re-entry re-places the same stable ids");
        assert_eq!(doc.definitions.len(), definition_count + 1);
        let definition_id = tab_definition_id(&doc);
        assert!(replaced.contains(&definition_id));
    }

    #[test]
    fn stable_id_collisions_take_numeric_suffixes() {
        let (mut doc, contours) = untabbed_split();
        seed_tab_definition(&mut doc);
        // A squatter holding one canonical id off-board: its ring stays
        // untabbed (no root inside), so placement still runs and suffixes.
        place_hand_tab(&mut doc, "gasket-tab/outline-0/e0/f33", "GT9", 200.0, 200.0);
        switch_to_carrier(&mut doc, &contours, GasketCarrier::Pcb);
        let tabs = tab_parts(&doc);
        // The squatter plus eight fresh tabs, one suffixed.
        assert_eq!(tabs.len(), 9);
        assert!(
            tabs.iter()
                .any(|tab| tab.id == "gasket-tab/outline-0/e0/f33-2"),
            "collision takes -2: {:?}",
            tabs.iter().map(|tab| &tab.id).collect::<Vec<_>>()
        );
    }

    #[test]
    fn legacy_guard_skips_sources_whose_destination_has_hand_tabs() {
        // Destination ring carries a hand tab while the source ring is empty:
        // placement must not double-place onto the hand tabs via projection.
        let (mut doc, contours) = mirrored_split();
        seed_tab_definition(&mut doc);
        place_hand_tab(&mut doc, "hand-right", "GT9", 100.0, 1.0);
        if let Some(layout) = doc.layouts.iter_mut().find(|layout| layout.id == "right") {
            layout.part_ids.push("hand-right".into());
        }
        let changed = switch_to_carrier(&mut doc, &contours, GasketCarrier::Pcb);
        assert!(
            tab_parts(&doc).is_empty(),
            "legacy destination skips mirrored placement"
        );
        assert_eq!(all_tab_parts(&doc).len(), 1);
        assert!(
            changed.iter().all(|id| !id.starts_with("gasket-tab/")),
            "{changed:?}"
        );
    }

    #[test]
    fn mirrored_split_places_source_only_and_projects_clean_copies() {
        let (mut doc, contours) = mirrored_split();
        let changed = switch_to_carrier(&mut doc, &contours, GasketCarrier::Pcb);
        // Canonical: four tabs on the left ring, homed on the left layout.
        let tabs = tab_parts(&doc);
        assert_eq!(tabs.len(), 4);
        for tab in &tabs {
            assert!(changed.contains(&tab.id));
            assert!(tab.pose.at.x < 65.0, "{} sits left", tab.id);
            assert!(tab.id.starts_with("gasket-tab/left/"), "{}", tab.id);
            let edge = tab
                .anchor
                .as_ref()
                .and_then(|anchor| anchor.edge.as_ref())
                .unwrap();
            assert_eq!(edge.region, "left");
        }
        let left = doc
            .layouts
            .iter()
            .find(|layout| layout.id == "left")
            .unwrap();
        assert_eq!(
            left.part_ids
                .iter()
                .filter(|id| id.starts_with("gasket-tab/"))
                .count(),
            4
        );
        let right = doc
            .layouts
            .iter()
            .find(|layout| layout.id == "right")
            .unwrap();
        assert!(
            right.part_ids.is_empty(),
            "canonical destination stays empty"
        );
        // Projected: eight tabs, the copies mirrored onto the right ring.
        let projected = boardstudio_core_mirrored_half::project_document(&doc);
        let geometry = projected.geometry();
        let projected_tabs: Vec<&Part> = geometry
            .parts
            .iter()
            .filter(|part| {
                part.id.starts_with("gasket-tab/") || part.id.contains("/part/gasket-tab/")
            })
            .collect();
        assert_eq!(projected_tabs.len(), 8);
        let mirrored = projected_tabs
            .iter()
            .filter(|tab| tab.pose.at.x > 65.0)
            .count();
        assert_eq!(mirrored, 4);
        for tab in projected_tabs
            .iter()
            .filter(|tab| tab.id.contains("/part/"))
        {
            let edge = tab
                .anchor
                .as_ref()
                .and_then(|anchor| anchor.edge.as_ref())
                .unwrap();
            assert_eq!(
                edge.region, "right",
                "derived copy evaluates on the mirrored ring"
            );
        }
        // Clean outline: every tab overlaps exactly one PCB body.
        let resolved = crate::geometry::resolve_board_outline_direct(geometry, "board").unwrap();
        assert_eq!(resolved.resolved_mounting_tabs.len(), 8);
        // The compiler resolves the projected tabs with no tab diagnostics
        // (the tiny fixture keeps its unrelated split-clearance error).
        let assembly = crate::mechanical::resolve(geometry, &resolved.board_contours);
        assert!(
            assembly.diagnostics.iter().all(|finding| {
                finding.severity != Severity::Error
                    || (!finding.message.contains("tab") && !finding.message.contains("Tab"))
            }),
            "{:?}",
            assembly.diagnostics
        );
    }

    #[test]
    fn second_board_destination_places_nothing_and_source_places_source_only() {
        let mut switch = definition("switch", "switch", None);
        switch.keycap = Some(Vec2 { x: 18.0, y: 18.0 });
        let mut doc = ProjectDoc::empty("doc", "Fixture");
        doc.boards.push(board("source", vec!["a".into()], 1.6));
        doc.boards.push(board("destination", vec![], 1.6));
        doc.parts = vec![part_at("a", "switch", 30.0, 20.0)];
        doc.definitions = vec![switch];
        doc.mechanical = Some(configuration("source"));
        doc.mirrored_pairs.push(MirroredPair {
            id: "half".into(),
            source: MirrorDestination::SecondBoard("source".into()),
            destination: MirrorDestination::SecondBoard("destination".into()),
            mapping: Pose2 {
                at: Vec2 { x: 130.0, y: 0.0 },
                rotation: 0.0,
            },
            overrides: vec![],
        });
        let contours = vec![
            BoardContours {
                board_id: "source".into(),
                contours: vec![rectangle(0.0, 0.0, 60.0, 40.0)],
            },
            BoardContours {
                board_id: "destination".into(),
                contours: vec![rectangle(70.0, 0.0, 130.0, 40.0)],
            },
        ];
        // The destination architecture still switches, but places no tabs.
        doc.mechanical = Some(configuration("destination"));
        switch_board_to_carrier(&mut doc, &contours, "destination", GasketCarrier::Pcb);
        assert!(tab_parts(&doc).is_empty());
        let stored = doc.mechanical.as_ref().unwrap();
        assert!(matches!(
            stored.architecture,
            EnclosureArchitecture::Gasket {
                carrier: GasketCarrier::Pcb,
                ..
            }
        ));
        // The source board places source-only tabs.
        doc.mechanical = Some(configuration("source"));
        switch_board_to_carrier(&mut doc, &contours, "source", GasketCarrier::Pcb);
        let tabs = tab_parts(&doc);
        assert_eq!(tabs.len(), 4);
        let destination = doc
            .boards
            .iter()
            .find(|board| board.id == "destination")
            .unwrap();
        assert!(destination.part_ids.is_empty());
    }

    #[test]
    fn preview_reports_per_half_regions_for_mirrored_placement_and_removal() {
        use crate::mechanical::edit::{
            GasketTabRegionSummary, MechanicalDependentChange, preview_edit,
        };
        let (mut doc, contours) = mirrored_split();
        doc.revision = 11;
        let target = MechanicalTarget::Board {
            board_id: "board".into(),
        };
        let preview = preview_edit(
            &doc,
            &contours,
            11,
            &MechanicalEdit {
                target: target.clone(),
                change: MechanicalChange::SetArchitecture(
                    EnclosureArchitecture::floating_pcb_gasket_default(),
                ),
                mounting_hole: None,
            },
        )
        .unwrap();
        let (placed_ids, placed_regions) = preview
            .dependent_changes
            .iter()
            .find_map(|change| match change {
                MechanicalDependentChange::AutoPlacedGasketTabs { part_ids, regions } => {
                    Some((part_ids, regions))
                }
                _ => None,
            })
            .expect("placed tabs in preview");
        assert_eq!(placed_ids.len(), 8);
        assert_eq!(
            placed_regions,
            &vec![
                GasketTabRegionSummary {
                    region_id: "left".into(),
                    label: "Left".into(),
                    authored_count: 4,
                    mirrored_count: 0,
                    mirrored_from: None,
                },
                GasketTabRegionSummary {
                    region_id: "right".into(),
                    label: "Right".into(),
                    authored_count: 0,
                    mirrored_count: 4,
                    mirrored_from: Some("left".into()),
                },
            ]
        );
        // Apply, then preview the removal: same shape, removed.
        crate::mechanical::edit::apply(
            &mut doc,
            &contours,
            &MechanicalEdit {
                target: target.clone(),
                change: MechanicalChange::SetArchitecture(
                    EnclosureArchitecture::floating_pcb_gasket_default(),
                ),
                mounting_hole: None,
            },
        )
        .unwrap();
        let removal = preview_edit(
            &doc,
            &contours,
            11,
            &MechanicalEdit {
                target,
                change: MechanicalChange::SetArchitecture(
                    EnclosureArchitecture::plate_tab_gasket_default(),
                ),
                mounting_hole: None,
            },
        )
        .unwrap();
        let (removed_ids, removed_regions) = removal
            .dependent_changes
            .iter()
            .find_map(|change| match change {
                MechanicalDependentChange::RemovedAutoGasketTabs { part_ids, regions } => {
                    Some((part_ids, regions))
                }
                _ => None,
            })
            .expect("removed tabs in preview");
        assert_eq!(removed_ids.len(), 8);
        assert_eq!(removed_regions, placed_regions);
    }

    #[test]
    fn missing_edge_keeps_last_valid_pose_and_reports_the_tab() {
        let (mut doc, contours) = mirrored_split();
        switch_to_carrier(&mut doc, &contours, GasketCarrier::Pcb);
        let tabs = tab_parts(&doc);
        assert_eq!(tabs.len(), 4);
        // Collapse the left ring's top edge: the top tabs' edges disappear.
        let OutlineFeature::Polygon { points, .. } = doc
            .outline
            .iter_mut()
            .find(|feature| feature.id() == "left")
            .unwrap()
        else {
            panic!("expected the left polygon");
        };
        *points = vec![
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 60.0, y: 0.0 },
            Vec2 { x: 60.0, y: 20.0 },
            Vec2 { x: 0.0, y: 20.0 },
        ];
        let top: Vec<&Part> = doc
            .parts
            .iter()
            .filter(|part| part.id.starts_with("gasket-tab/left/e0/") && part.pose.at.y > 30.0)
            .collect();
        assert_eq!(top.len(), 2);
        for tab in top {
            let evaluated = crate::matrix::layout::evaluated_part_pose(&doc, tab);
            assert_eq!(
                evaluated.at, tab.pose.at,
                "{} keeps its last valid pose",
                tab.id
            );
        }
        let err = crate::geometry::resolve_board_outline_direct(&doc, "board")
            .err()
            .expect("the rootless tab fails outline resolution");
        assert!(
            err.contains("must overlap exactly one PCB body"),
            "unexpected diagnostic: {err}"
        );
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
