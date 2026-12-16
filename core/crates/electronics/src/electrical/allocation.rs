//! GPIO pin allocation and net finalization.
use super::helpers::diagnostic;
use crate::model::{ElectricalHandoffBaseline, Net};
use boardstudio_model::electrical::ElectricalDiagnostic;
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn allocate_pins<'a>(
    functions: &[String],
    capabilities: &[&'a crate::electrical_profiles::PinCapability],
    locks: &BTreeMap<String, String>,
    baseline: Option<&ElectricalHandoffBaseline>,
    previous: Option<&BTreeMap<String, String>>,
    diagnostics: &mut Vec<ElectricalDiagnostic>,
) -> (
    BTreeMap<String, &'a crate::electrical_profiles::PinCapability>,
    BTreeSet<&'a str>,
) {
    let mut allocated = BTreeMap::new();
    let mut used = BTreeSet::new();
    for function in functions {
        let lock = locks.get(function);
        let protected = baseline.and_then(|item| item.assignments.get(function));
        let Some(value) = lock.or(protected) else {
            continue;
        };
        let requested = capabilities
            .iter()
            .copied()
            .find(|pin| pin.terminal == value || pin.firmware_gpio == value);
        if let (Some(_), Some(protected)) = (lock, protected)
            && !requested
                .is_some_and(|pin| pin.terminal == protected || pin.firmware_gpio == protected)
        {
            diagnostic(
                diagnostics,
                "protected-pin-change",
                format!(
                    "{function} was handed off on {protected}; review a remap before changing it"
                ),
                None,
            );
        }
        match requested {
            Some(pin) if used.insert(pin.firmware_gpio) => {
                allocated.insert(function.clone(), pin);
            }
            Some(_) => diagnostic(
                diagnostics,
                "conflicting-lock",
                format!("{function} conflicts with another assignment to {value}"),
                None,
            ),
            None => diagnostic(
                diagnostics,
                "unavailable-locked-pin",
                format!(
                    "{function} requires {value}; review the pin assignment before changing it"
                ),
                None,
            ),
        }
    }
    // Reserve all reusable assignments before choosing any fresh GPIO.
    for reuse in [true, false] {
        for function in functions {
            if allocated.contains_key(function)
                || locks.contains_key(function)
                || baseline.is_some_and(|item| item.assignments.contains_key(function))
            {
                continue;
            }
            let previous_pin = if reuse {
                let Some(id) = previous.and_then(|pins| pins.get(function)) else {
                    continue;
                };
                Some(id)
            } else {
                None
            };
            if let Some(pin) = capabilities.iter().copied().find(|pin| {
                previous_pin.is_none_or(|id| pin.terminal == id)
                    && !used.contains(pin.firmware_gpio)
            }) {
                used.insert(pin.firmware_gpio);
                allocated.insert(function.clone(), pin);
            } else if !reuse {
                diagnostic(
                    diagnostics,
                    "insufficient-controller-pins",
                    format!(
                        "No available GPIO for {function}. Choose a larger controller or change wiring mode explicitly."
                    ),
                    None,
                );
            }
        }
    }
    (allocated, used)
}

pub(super) fn finalize_nets(
    mut nets: BTreeMap<String, Net>,
    prefix: &str,
    manual_nets: &[Net],
    diagnostics: &mut Vec<ElectricalDiagnostic>,
) -> Vec<Net> {
    for net in nets.values_mut() {
        net.pins
            .sort_unstable_by(|a, b| (&a.part_id, &a.pad_id).cmp(&(&b.part_id, &b.pad_id)));
        net.pins.dedup();
        for pin in &net.pins {
            if let Some(manual) = manual_nets
                .iter()
                .find(|other| !other.id.starts_with(prefix) && other.pins.contains(pin))
            {
                diagnostic(
                    diagnostics,
                    "manual-net-conflict",
                    format!(
                        "{} already belongs to manual net {}; review it before automatic wiring",
                        pin.part_id, manual.name
                    ),
                    Some(&pin.part_id),
                );
            }
        }
    }
    nets.into_values()
        .filter(|net| !net.pins.is_empty())
        .collect()
}
