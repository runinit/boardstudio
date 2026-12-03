//! Plan materialization onto a project document and handoff assignment helpers.
use super::helpers::definition;
use crate::model::*;
use boardstudio_model::electrical::{ElectricalMode, ElectricalPlan};
use std::collections::{BTreeMap, BTreeSet};

pub fn materialize(document: &mut ProjectDoc, plan: &ElectricalPlan) -> Result<(), String> {
    materialize_reviewed(document, plan, false)
}

pub fn materialize_reviewed(
    document: &mut ProjectDoc,
    plan: &ElectricalPlan,
    draft: bool,
) -> Result<(), String> {
    if plan.revision != document.revision {
        return Err("Wiring plan is stale; resolve the current board".into());
    }
    if plan.diagnostics.iter().any(|item| {
        item.severity == "error"
            && (!draft
                || matches!(
                    item.code.as_str(),
                    "manual-net-conflict"
                        | "conflicting-lock"
                        | "unavailable-locked-pin"
                        | "protected-pin-change"
                ))
    }) {
        return Err("Resolve wiring findings before applying the plan".into());
    }
    let board_id = plan
        .board_id
        .as_ref()
        .ok_or("Wiring plan has no PCB design")?;
    let board = document
        .boards
        .iter()
        .find(|board| board.id == *board_id)
        .ok_or("PCB design is missing")?;
    for net in &plan.nets {
        for pin in &net.pins {
            if !board.part_ids.contains(&pin.part_id)
                || !document
                    .parts
                    .iter()
                    .find(|part| part.id == pin.part_id)
                    .and_then(|part| definition(document, part))
                    .is_some_and(|definition| {
                        definition.pads.iter().any(|pad| {
                            pad.id == pin.pad_id
                                && (pad.plated != Some(false) || pad.drill.is_none())
                        })
                    })
            {
                return Err(format!(
                    "Wiring contains a missing or non-electrical pad: {}/{}",
                    pin.part_id, pin.pad_id
                ));
            }
        }
    }
    let prefix = format!("generated/electrical/{board_id}/");
    let removed = document
        .nets
        .iter()
        .filter(|net| net.id.starts_with(&prefix))
        .map(|net| net.id.clone())
        .collect::<BTreeSet<_>>();
    document.nets.retain(|net| !removed.contains(&net.id));
    for board in &mut document.boards {
        board.net_ids.retain(|id| !removed.contains(id));
    }
    document.nets.extend(plan.nets.clone());
    // Keep generated silkscreen in sync with the applied terminal nets.
    let board_index = document
        .boards
        .iter()
        .position(|board| board.id == *board_id)
        .ok_or("PCB design is missing")?;
    let board_parts = document.boards[board_index]
        .part_ids
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>();
    sync_terminal_parameters_for_parts(document, &board_parts);

    document.boards[board_index]
        .net_ids
        .extend(plan.nets.iter().map(|net| net.id.clone()));
    let hardware = document.hardware.get_or_insert_with(Default::default);
    let entry = hardware.board_mut_or_insert(board_id);
    entry.assignments = handoff_assignments(plan);
    if plan.mode == ElectricalMode::Direct {
        entry.assignments.extend(
            plan.assignments
                .iter()
                .map(|assignment| (assignment.key_id.clone(), assignment.column_pin.clone())),
        );
    } else {
        entry.assignments.extend(
            plan.row_pins
                .iter()
                .enumerate()
                .map(|(i, pin)| (format!("row/{i}"), pin.clone()))
                .chain(
                    plan.column_pins
                        .iter()
                        .enumerate()
                        .map(|(i, pin)| (format!("column/{i}"), pin.clone())),
                ),
        );
    }
    entry.mode = plan.mode;
    entry.controller_part_id = plan.controller_part_id.clone();
    Ok(())
}

/// Synchronize generated terminal labels from existing nets for selected parts.
pub fn sync_terminal_parameters_for_parts(document: &mut ProjectDoc, part_ids: &BTreeSet<String>) {
    let ProjectDoc {
        parts,
        definitions,
        nets,
        ..
    } = document;
    for part in parts.iter_mut().filter(|part| part_ids.contains(&part.id)) {
        let Some(definition) = definitions.iter().find(|definition| {
            definition.id == part.definition_id && definition.generator.is_some()
        }) else {
            continue;
        };
        for (terminal, pads) in &definition.terminals {
            let net = nets.iter().find(|net| {
                net.pins
                    .iter()
                    .any(|pin| pin.part_id == part.id && pads.contains(&pin.pad_id))
            });
            let parameters = part
                .generator_parameters
                .get_or_insert_with(Default::default);
            if let Some(net) = net {
                parameters.insert(terminal.clone(), serde_json::json!(net.name));
            } else {
                parameters.remove(terminal);
            }
        }
    }
}

pub fn handoff_assignments(plan: &ElectricalPlan) -> BTreeMap<String, String> {
    // Protect fabricated signal assignments. A reversible population can map
    // those signals to different module GPIOs without changing the PCB copper.
    let mut pins = plan
        .peripheral_terminals
        .iter()
        .map(|(function, terminal)| {
            let canonical = plan
                .module_aliases
                .iter()
                .find(|(_, module)| *module == terminal)
                .map(|(source, _)| source)
                .unwrap_or(terminal);
            (function.clone(), canonical.clone())
        })
        .collect::<BTreeMap<_, _>>();
    if plan.mode == ElectricalMode::Direct {
        pins.extend(
            plan.assignments
                .iter()
                .filter(|assignment| !assignment.column_pin.is_empty())
                .map(|assignment| (assignment.key_id.clone(), assignment.column_pin.clone())),
        );
    } else {
        pins.extend(
            plan.row_pins
                .iter()
                .enumerate()
                .filter(|(_, pin)| !pin.is_empty())
                .map(|(i, pin)| (format!("row/{i}"), pin.clone()))
                .chain(
                    plan.column_pins
                        .iter()
                        .enumerate()
                        .filter(|(_, pin)| !pin.is_empty())
                        .map(|(i, pin)| (format!("column/{i}"), pin.clone())),
                ),
        );
    }
    pins
}

// A downloaded handoff is outside edit history. Undo cannot erase knowledge of it.
pub fn preserve_handoff(previous: &ProjectDoc, next: &mut ProjectDoc) {
    let Some(old) = &previous.hardware else {
        return;
    };
    for config in &old.boards {
        let Some(baseline) = &config.protected_handoff else {
            continue;
        };
        let hardware = next.hardware.get_or_insert_with(Default::default);
        hardware
            .board_mut_or_insert(&config.board_id)
            .protected_handoff = Some(baseline.clone());
    }
}
