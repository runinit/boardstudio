//! Key population, required signal, and jumper recipe discovery.
use super::helpers::{MatrixKey, definition, diagnostic, diode_terminals, pins, terminal};
use crate::model::*;
use boardstudio_model::electrical::{ElectricalDiagnostic, ElectricalMode};
use std::collections::{BTreeMap, BTreeSet};

/// Discover the logical key population before any pin allocation occurs.
/// Keeping this separate makes the electrical planner operate on one stable,
/// board-scoped view of the layout.
pub(super) fn discover_keys<'a>(
    doc: &'a ProjectDoc,
    board: &Board,
    mode: ElectricalMode,
    diagnostics: &mut Vec<ElectricalDiagnostic>,
) -> Vec<MatrixKey<'a>> {
    let mut keys = vec![];
    for matrix in &doc.matrices {
        if matrix.board_id.as_ref().is_some_and(|id| id != &board.id) {
            continue;
        }
        let prefix = format!("matrix/{}/", matrix.id);
        let mut members = BTreeMap::new();
        for row in 0..matrix.rows {
            for column in 0..matrix.columns {
                if matrix
                    .cells
                    .iter()
                    .any(|cell| cell.row == row && cell.column == column && !cell.enabled)
                {
                    continue;
                }
                members.insert((row, column), format!("{prefix}r{row}c{column}"));
            }
        }
        for column in 0..matrix.columns {
            for row in 0..matrix.rows {
                let Some(id) = members.get(&(row, column)) else {
                    continue;
                };
                let Some(part) = doc
                    .parts
                    .iter()
                    .find(|part| part.id == *id && board.part_ids.contains(&part.id))
                else {
                    continue;
                };
                let Some(definition) = definition(doc, part) else {
                    continue;
                };
                if crate::inputs::profile(definition).press.is_some()
                    && crate::inputs::scan_mode(doc, part) != crate::inputs::PressScanMode::Matrix
                {
                    continue;
                }
                let companions = doc
                    .parts
                    .iter()
                    .filter(|candidate| {
                        candidate.id.starts_with(&format!("{id}/"))
                            && board.part_ids.contains(&candidate.id)
                    })
                    .filter_map(|candidate| {
                        let definition = doc
                            .definitions
                            .iter()
                            .find(|definition| definition.id == candidate.definition_id)?;
                        diode_terminals(definition).map(|_| (candidate, definition))
                    })
                    .collect::<Vec<_>>();
                if mode == ElectricalMode::Matrix && companions.len() != 1 {
                    diagnostic(
                        diagnostics,
                        "matrix-diode-required",
                        format!(
                            "{} needs exactly one diode with known polarity",
                            part.reference
                        ),
                        Some(id),
                    );
                }
                if pins(definition, terminal(definition, true), id).is_empty()
                    || pins(definition, terminal(definition, false), id).is_empty()
                {
                    diagnostic(
                        diagnostics,
                        "switch-terminals-missing",
                        format!("{} needs two named switch terminals", part.reference),
                        Some(id),
                    );
                }
                keys.push(MatrixKey {
                    part,
                    definition,
                    matrix,
                    diode: companions.first().copied(),
                });
            }
        }
    }
    keys
}

pub(super) fn resolve_jumpers(
    doc: &ProjectDoc,
    board: &Board,
    config: Option<&ElectricalBoardConfiguration>,
    instance: Option<&PhysicalBoardInstance>,
    controller_id: Option<&String>,
    diagnostics: &mut Vec<ElectricalDiagnostic>,
) -> (
    Vec<crate::electrical_jumpers::JumperRecipe>,
    BTreeMap<String, String>,
) {
    let mut recipes = vec![];
    let mut aliases = BTreeMap::new();
    for part in doc
        .parts
        .iter()
        .filter(|part| board.part_ids.contains(&part.id))
    {
        let Some(definition) = definition(doc, part) else {
            continue;
        };
        let mut populated = part.clone();
        if instance.is_some_and(|item| item.flipped) {
            populated.side = if part.side == Side::Front {
                Side::Back
            } else {
                Side::Front
            };
            populated
                .generator_parameters
                .get_or_insert_with(Default::default)
                .insert(
                    "side".into(),
                    serde_json::json!(if populated.side == Side::Front {
                        "F"
                    } else {
                        "B"
                    }),
                );
        }
        if let Some(recipe) = crate::electrical_jumpers::describe(&populated, definition) {
            diagnostics.extend(recipe.diagnostics.iter().map(|item| ElectricalDiagnostic {
                code: item.code.clone(),
                severity: item.severity.clone(),
                message: format!("{}: {}", part.reference, item.message),
                key_id: Some(part.id.clone()),
            }));
            if controller_id == Some(&part.id) {
                aliases.extend(recipe.terminal_aliases.clone());
            }
            if let Some(config) = config {
                for site in &recipe.sites {
                    if let Some(state) = config.jumper_states.get(&site.id)
                        && (*state == crate::electrical_profiles::JumperState::Bridged)
                            != site.close
                    {
                        diagnostic(
                            diagnostics,
                            "jumper-state-conflict",
                            format!(
                                "{}: jumper {} disagrees with the selected population face",
                                part.reference, site.id
                            ),
                            Some(&part.id),
                        );
                    }
                }
            }
            recipes.push(recipe);
        } else if part.generator_flag(definition, "reversible", false)
            && definition
                .generator
                .as_ref()
                .is_some_and(|generator| generator.source.contains("nice_view"))
        {
            diagnostic(
                diagnostics,
                "jumper-profile-required",
                format!("{} needs a reviewed jumper recipe", part.reference),
                Some(&part.id),
            );
        }
    }
    (recipes, aliases)
}

pub(super) fn required_signals<'a>(
    peripherals: &[crate::electrical_peripherals::PeripheralRequirement],
    mode: ElectricalMode,
    rows: usize,
    columns: usize,
    keys: impl Iterator<Item = &'a MatrixKey<'a>>,
) -> Vec<String> {
    let mut functions = peripherals
        .iter()
        .flat_map(|peripheral| {
            peripheral
                .gpio_terminals
                .iter()
                .map(|(_, function)| function.clone())
        })
        .collect::<BTreeSet<_>>();
    if mode == ElectricalMode::Matrix {
        functions.extend((0..rows).map(|row| format!("row/{row}")));
        functions.extend((0..columns).map(|column| format!("column/{column}")));
    } else {
        functions.extend(keys.map(|key| key.part.id.clone()));
    }
    functions.into_iter().collect()
}
