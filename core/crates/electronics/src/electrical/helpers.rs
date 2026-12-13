//! Shared electrical plan helpers for definitions, terminals, nets, and diagnostics.
use crate::hash::sha256_hex;
use crate::model::*;
use boardstudio_model::electrical::ElectricalDiagnostic;
use serde::Serialize;
use std::collections::BTreeMap;

pub(super) struct MatrixKey<'a> {
    pub(super) part: &'a Part,
    pub(super) definition: &'a PartDefinition,
    pub(super) matrix: &'a Matrix,
    pub(super) diode: Option<(&'a Part, &'a PartDefinition)>,
}

pub(super) fn diagnostic(
    items: &mut Vec<ElectricalDiagnostic>,
    code: &str,
    message: impl Into<String>,
    key: Option<&str>,
) {
    items.push(ElectricalDiagnostic {
        code: code.into(),
        severity: "error".into(),
        message: message.into(),
        key_id: key.map(str::to_string),
    });
}

pub(super) fn definition<'a>(doc: &'a ProjectDoc, part: &Part) -> Option<&'a PartDefinition> {
    doc.definitions
        .iter()
        .find(|item| item.id == part.definition_id)
}

pub(super) fn pins(definition: &PartDefinition, terminal: &str, part: &str) -> Vec<Pin> {
    let ids = definition
        .terminals
        .get(terminal)
        .cloned()
        .unwrap_or_else(|| {
            definition
                .pads
                .iter()
                .filter(|pad| pad.id == terminal)
                .map(|pad| pad.id.clone())
                .collect()
        });
    ids.into_iter()
        .filter(|id| {
            definition
                .pads
                .iter()
                .any(|pad| pad.id == *id && (pad.plated != Some(false) || pad.drill.is_none()))
        })
        .map(|pad_id| Pin {
            part_id: part.into(),
            pad_id,
        })
        .collect()
}

pub(super) fn terminal(definition: &PartDefinition, row: bool) -> &str {
    if let Some(press) = definition
        .input_profile
        .as_ref()
        .and_then(|p| p.press.as_ref())
    {
        return if row { &press.row } else { &press.column };
    }
    definition
        .matrix_terminals
        .as_ref()
        .map(|terminals| {
            if row {
                terminals.row.as_str()
            } else {
                terminals.column.as_str()
            }
        })
        .unwrap_or(if row { "one" } else { "two" })
}

pub(super) fn diode_terminals(definition: &PartDefinition) -> Option<(&str, &str)> {
    // Only known semantic terminals qualify; pad numbers never establish polarity.
    for (anode, cathode) in [("anode", "cathode"), ("A", "K"), ("from", "to")] {
        let known_source = definition
            .generator
            .as_ref()
            .is_some_and(|generator| generator.source == "ceoloide/diode_tht_sod123");
        if anode == "from" && !known_source {
            continue;
        }
        if !pins(definition, anode, "").is_empty() && !pins(definition, cathode, "").is_empty() {
            return Some((anode, cathode));
        }
    }
    None
}

pub(super) fn add_net(
    nets: &mut BTreeMap<String, Net>,
    prefix: &str,
    suffix: &str,
    pins: Vec<Pin>,
) {
    let id = format!("{prefix}{suffix}");
    nets.entry(id.clone())
        .or_insert_with(|| Net {
            id,
            name: suffix.replace('/', "_").to_uppercase(),
            pins: vec![],
        })
        .pins
        .extend(pins);
}

pub(super) fn signature<T: Serialize>(value: &T) -> String {
    sha256_hex(&serde_json::to_vec(value).unwrap_or_default())
}
