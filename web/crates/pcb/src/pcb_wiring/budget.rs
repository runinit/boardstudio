//! Controller pin budget over every required signal, allocated or not, and
//! the protected-assignment review a wiring-mode switch must pass.
use boardstudio_core_mechanical_base::electrical::{self, ElectricalMode, ElectricalPlan};
use boardstudio_model::model::ElectricalHandoffBaseline;

/// Pin demand of one plan. `required` counts every scan line, direct key and
/// peripheral GPIO signal, including those the controller could not allocate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PinBudget {
    pub required: usize,
    pub allocated: usize,
    pub free: usize,
}

impl PinBudget {
    pub(crate) fn of(plan: &ElectricalPlan) -> Self {
        let (scan_required, scan_allocated) = match plan.mode {
            ElectricalMode::Matrix => {
                let lines = plan.row_pins.iter().chain(&plan.column_pins);
                (
                    plan.row_pins.len() + plan.column_pins.len(),
                    lines.filter(|pin| !pin.is_empty()).count(),
                )
            }
            ElectricalMode::Direct => (
                plan.assignments.len(),
                plan.assignments
                    .iter()
                    .filter(|assignment| !assignment.column_pin.is_empty())
                    .count(),
            ),
        };
        let peripheral_allocated = plan.peripheral_terminals.len();
        let peripheral_required = plan
            .peripherals
            .iter()
            .flat_map(|peripheral| peripheral.gpio_terminals.iter())
            .map(|(_, function)| function.as_str())
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            .max(peripheral_allocated);
        Self {
            required: scan_required + peripheral_required,
            allocated: scan_allocated + peripheral_allocated,
            free: plan.free_pins.len(),
        }
    }

    pub(crate) fn unallocated(self) -> usize {
        self.required - self.allocated
    }

    /// Whether the controller has a pin for every required signal.
    pub(crate) fn fits(self) -> bool {
        self.unallocated() == 0
    }
}

pub(crate) fn other_mode(mode: ElectricalMode) -> ElectricalMode {
    match mode {
        ElectricalMode::Matrix => ElectricalMode::Direct,
        ElectricalMode::Direct => ElectricalMode::Matrix,
    }
}

/// One handed-off assignment a proposed plan would move or drop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProtectedChange {
    pub function: String,
    pub handed_off: String,
    pub proposed: Option<String>,
}

/// Handed-off assignments `proposed` does not keep on their protected pin.
pub(crate) fn protected_changes(
    baseline: &ElectricalHandoffBaseline,
    proposed: &ElectricalPlan,
) -> Vec<ProtectedChange> {
    let next = electrical::handoff_assignments(proposed);
    baseline
        .assignments
        .iter()
        .filter(|(function, pin)| next.get(*function) != Some(*pin))
        .map(|(function, pin)| ProtectedChange {
            function: function.clone(),
            handed_off: pin.clone(),
            proposed: next.get(function).cloned(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::mode::test_support::plan;
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn budget_counts_unallocated_scan_lines_and_peripheral_signals() {
        let mut matrix = plan(&[]);
        matrix.row_pins = vec!["P0".into(), String::new()];
        matrix.column_pins = vec!["P1".into()];
        matrix.peripherals = serde_json::from_value(serde_json::json!([{
            "partId": "enc", "source": "enc", "kind": "rotary",
            "gpioTerminals": [["A", "A"], ["B", "B"]], "fixedTerminals": []
        }]))
        .expect("peripheral fixture");
        matrix.peripheral_terminals = BTreeMap::from([("enc/A".into(), "P3".into())]);
        let budget = PinBudget::of(&matrix);
        assert_eq!(
            budget,
            PinBudget {
                required: 5,
                allocated: 3,
                free: 1
            }
        );
        assert_eq!(budget.unallocated(), 2);
        assert!(!budget.fits());

        let mut direct = plan(&[]);
        direct.mode = ElectricalMode::Direct;
        direct.assignments = serde_json::from_value(serde_json::json!([
            {"keyId": "k0", "matrixId": "m", "row": 0, "column": 0, "rowPin": "", "columnPin": "P0",
             "locked": false, "rowFirmwareGpio": null, "columnFirmwareGpio": null, "directGpio": null},
            {"keyId": "k1", "matrixId": "m", "row": 0, "column": 1, "rowPin": "", "columnPin": "",
             "locked": false, "rowFirmwareGpio": null, "columnFirmwareGpio": null, "directGpio": null}
        ]))
        .expect("assignment fixture");
        let budget = PinBudget::of(&direct);
        assert_eq!((budget.required, budget.allocated), (2, 1));
        assert_eq!(other_mode(ElectricalMode::Direct), ElectricalMode::Matrix);
    }

    #[test]
    fn protected_changes_list_moved_and_dropped_handoff_assignments() {
        let baseline = ElectricalHandoffBaseline {
            fingerprint: "f".into(),
            revision: 3,
            assignments: BTreeMap::from([
                ("row/0".into(), "P0".into()),
                ("column/0".into(), "P9".into()),
            ]),
        };
        let kept = plan(&[]);
        // `row/0` stays on P0; `column/0` moved from P9 to P1.
        assert_eq!(
            protected_changes(&baseline, &kept),
            [ProtectedChange {
                function: "column/0".into(),
                handed_off: "P9".into(),
                proposed: Some("P1".into()),
            }]
        );
        let mut direct = kept.clone();
        direct.mode = ElectricalMode::Direct;
        assert_eq!(protected_changes(&baseline, &direct).len(), 2);
        assert!(
            protected_changes(&baseline, &direct)
                .iter()
                .all(|change| change.proposed.is_none())
        );
    }
}
