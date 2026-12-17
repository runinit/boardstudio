//! Accepted selected-board assignment pin rows and lock edits.
use super::PcbWiringSource;
use boardstudio_application::{AcceptedSnapshot, Resolution};
use boardstudio_core_electronics::electrical::{ElectricalMode, ElectricalPlan};
use boardstudio_model::model::ProjectDoc;
use boardstudio_web_ui_shared::inspector_fields::{SelectField, TOUCH_CLS};
use boardstudio_web_ui_shared::inspector_primitives::SubSection;
use boardstudio_web_ui_shared::ui::toggle_group::{ToggleGroup, ToggleItem};
use dioxus::prelude::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PcbWiringPinAssignment {
    pub id: String,
    pub label: String,
    pub detail: Option<String>,
    pub value: Option<String>,
    pub locked: bool,
}

pub(super) struct PcbWiringPinGroups<'a> {
    pub rows: Vec<&'a PcbWiringPinAssignment>,
    pub columns: Vec<&'a PcbWiringPinAssignment>,
    pub other: Vec<&'a PcbWiringPinAssignment>,
}

pub(super) fn group_assignments(assignments: &[PcbWiringPinAssignment]) -> PcbWiringPinGroups<'_> {
    let mut groups = PcbWiringPinGroups {
        rows: Vec::new(),
        columns: Vec::new(),
        other: Vec::new(),
    };
    for assignment in assignments {
        match assignment.id.split_once('/') {
            Some(("row", _)) => groups.rows.push(assignment),
            Some(("column", _)) => groups.columns.push(assignment),
            _ => groups.other.push(assignment),
        }
    }
    groups
}

/// Write the selected value into the existing Core lock map; `pin: None` removes it.
pub(super) fn pins_resolver(
    board_id: String,
    assignment_id: String,
    pin: Option<String>,
) -> impl FnOnce(&AcceptedSnapshot) -> Resolution {
    move |accepted: &AcceptedSnapshot| {
        Resolution::replace_document(accepted, |accepted, replacement| {
            if !replacement.boards.iter().any(|board| board.id == board_id) {
                return Err("The board was deleted.".into());
            }
            let plan = super::mode::resolve_preview_plan(&accepted.document, &board_id);
            if !pin_edit_is_available(
                &accepted.document,
                &plan,
                &board_id,
                &assignment_id,
                pin.as_deref(),
            ) {
                // Clearing a lock that no longer exists is already the desired state:
                // leave the document untouched and the resolver resolves Unchanged.
                let lock_gone = pin.is_none()
                    && !accepted.document.hardware.as_ref().is_some_and(|hardware| {
                        hardware.boards.iter().any(|board| {
                            board.board_id == board_id && board.locks.contains_key(&assignment_id)
                        })
                    });
                return if lock_gone {
                    Ok(Some(Vec::new()))
                } else {
                    Err(
                        "The assignment or selected pin is no longer available on this board."
                            .into(),
                    )
                };
            }
            if let Some(proposal) = propose_pin_lock(
                &accepted.document,
                &board_id,
                &assignment_id,
                pin.as_deref(),
            ) {
                *replacement = proposal;
            }
            Ok(Some(vec![board_id.clone()]))
        })
    }
}

pub fn assignments(source: &PcbWiringSource, plan: &ElectricalPlan) -> Vec<PcbWiringPinAssignment> {
    let board_id = &source.identity.scope.board_id;
    let configuration = source.document.hardware.as_ref().and_then(|hardware| {
        hardware
            .boards
            .iter()
            .find(|item| &item.board_id == board_id)
    });
    let locked = |id: &str| {
        configuration
            .and_then(|item| item.locks.get(id))
            .is_some_and(|pin| !pin.is_empty())
    };
    let mut rows = Vec::new();
    match plan.mode {
        ElectricalMode::Matrix => {
            rows.extend(plan.row_pins.iter().enumerate().map(|(index, pin)| {
                let id = format!("row/{index}");
                PcbWiringPinAssignment {
                    label: format!("Row {}", index + 1),
                    locked: locked(&id),
                    id,
                    detail: None,
                    value: (!pin.is_empty()).then(|| pin.clone()),
                }
            }));
            rows.extend(plan.column_pins.iter().enumerate().map(|(index, pin)| {
                let id = format!("column/{index}");
                PcbWiringPinAssignment {
                    label: format!("Column {}", index + 1),
                    locked: locked(&id),
                    id,
                    detail: None,
                    value: (!pin.is_empty()).then(|| pin.clone()),
                }
            }));
        }
        ElectricalMode::Direct => {
            rows.extend(plan.assignments.iter().map(|assignment| {
                let id = assignment.key_id.clone();
                PcbWiringPinAssignment {
                    label: source
                        .document
                        .parts
                        .iter()
                        .find(|part| part.id == id)
                        .map_or_else(|| id.clone(), |part| part.reference.clone()),
                    locked: locked(&id),
                    id,
                    detail: Some(
                        assignment
                            .direct_gpio
                            .clone()
                            .unwrap_or_else(|| "Unresolved".into()),
                    ),
                    value: (!assignment.column_pin.is_empty())
                        .then(|| assignment.column_pin.clone()),
                }
            }));
        }
    }
    rows.extend(
        plan.peripheral_terminals
            .iter()
            .map(|(id, pin)| PcbWiringPinAssignment {
                label: peripheral_label(id),
                detail: plan.peripheral_pins.get(id).cloned(),
                value: (!pin.is_empty()).then(|| pin.clone()),
                locked: locked(id),
                id: id.clone(),
            }),
    );
    rows
}

pub fn pin_choices(row: &PcbWiringPinAssignment, plan: &ElectricalPlan) -> Vec<String> {
    let mut pins = Vec::new();
    if let Some(value) = row.value.as_ref() {
        pins.push(value.clone());
    }
    for value in &plan.free_pins {
        if !pins.contains(value) {
            pins.push(value.clone());
        }
    }
    pins
}

pub fn pin_edit_is_available(
    document: &ProjectDoc,
    plan: &ElectricalPlan,
    board_id: &str,
    assignment_id: &str,
    pin: Option<&str>,
) -> bool {
    if pin.is_none() {
        return document
            .hardware
            .as_ref()
            .and_then(|hardware| {
                hardware
                    .boards
                    .iter()
                    .find(|configuration| configuration.board_id == board_id)
            })
            .is_some_and(|configuration| configuration.locks.contains_key(assignment_id));
    }
    let current = match assignment_id {
        value if value.starts_with("row/") && plan.mode == ElectricalMode::Matrix => value[4..]
            .parse::<usize>()
            .ok()
            .and_then(|index| plan.row_pins.get(index)),
        value if value.starts_with("column/") && plan.mode == ElectricalMode::Matrix => value[7..]
            .parse::<usize>()
            .ok()
            .and_then(|index| plan.column_pins.get(index)),
        _ if plan.mode == ElectricalMode::Direct => plan
            .assignments
            .iter()
            .find(|assignment| assignment.key_id == assignment_id)
            .map(|assignment| &assignment.column_pin)
            .or_else(|| plan.peripheral_terminals.get(assignment_id)),
        _ => plan.peripheral_terminals.get(assignment_id),
    };
    let Some(current) = current else {
        return false;
    };
    match pin {
        Some("") => true,
        Some(value) => value == current || plan.free_pins.iter().any(|free| free == value),
        None => false,
    }
}

pub fn propose_pin_lock(
    document: &ProjectDoc,
    board_id: &str,
    assignment_id: &str,
    pin: Option<&str>,
) -> Option<ProjectDoc> {
    document
        .boards
        .iter()
        .any(|board| board.id == board_id)
        .then_some(())?;
    let mut proposal = document.clone();
    let hardware = proposal.hardware.get_or_insert_with(Default::default);
    let index = hardware
        .boards
        .iter()
        .position(|configuration| configuration.board_id == board_id);
    let configuration = if let Some(index) = index {
        &mut hardware.boards[index]
    } else {
        hardware.boards.push(Default::default());
        let configuration = hardware.boards.last_mut()?;
        configuration.board_id = board_id.to_owned();
        configuration
    };
    match pin {
        Some(pin) => {
            configuration
                .locks
                .insert(assignment_id.to_owned(), pin.to_owned());
        }
        None => {
            configuration.locks.remove(assignment_id)?;
        }
    }
    Some(proposal)
}

/// One bordered assignment group; empty groups render nothing.
pub(super) fn assignment_group(
    title: &str,
    rows: &[&PcbWiringPinAssignment],
    plan: &ElectricalPlan,
    on_pin: EventHandler<(String, Option<String>)>,
) -> Element {
    if rows.is_empty() {
        return rsx! {};
    }
    rsx! {
        SubSection { title: title.to_owned(), badge: rows.len().to_string(),
            for row in rows.iter() {
                {assignment_row(row, plan, on_pin)}
            }
        }
    }
}

pub(super) fn assignment_row(
    row: &PcbWiringPinAssignment,
    plan: &ElectricalPlan,
    on_pin: EventHandler<(String, Option<String>)>,
) -> Element {
    let assignment_id = row.id.clone();
    let choices = pin_choices(row, plan);
    let lock_label = if row.locked { "Unlock" } else { "Lock" };
    rsx! {
        div { class: "od-pin-row", key: "{row.id}",
            div { class: "min-w-0",
                strong { class: "block truncate font-medium text-foreground", "{row.label}" }
                if let Some(detail) = row.detail.as_deref() {
                    small { class: "block truncate text-[0.625rem] text-muted-foreground", "{detail}" }
                }
            }
            SelectField::<String> {
                label: format!("Pin for {}", row.label), aria_label: format!("Pin for {}", row.label),
                value: row.value.clone().unwrap_or_default(), disabled: row.locked, hide_label: true,
                options: std::iter::once((String::new(), "Unresolved".into())).chain(choices.into_iter().map(|pin| (pin.clone(), pin))).collect(),
                on_commit: {
                    let assignment_id = assignment_id.clone();
                    move |value: String| on_pin.call((assignment_id.clone(), Some(value)))
                },
            }
            ToggleGroup { aria_label: format!("Pin lock for {}", row.label), horizontal: true,
                pressed: Some(if row.locked { [0usize].into_iter().collect() } else { std::collections::HashSet::new() }),
                on_pressed_change: {
                    let current_pin = row.value.clone();
                    let locked = row.locked;
                    move |_: std::collections::HashSet<usize>| {
                        if locked || current_pin.is_some() {
                            on_pin.call((assignment_id.clone(), if locked { None } else { current_pin.clone() }));
                        }
                    }
                },
                ToggleItem { index: 0usize, aria_label: "{lock_label} {row.label}", class: TOUCH_CLS, "{lock_label}" }
            }
        }
    }
}

fn peripheral_label(id: &str) -> String {
    id.strip_prefix("peripheral/")
        .map(|name| {
            name.rsplit('/')
                .take(2)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join(" · ")
        })
        .unwrap_or_else(|| id.to_owned())
}

#[cfg(test)]
mod tests {
    use super::super::mode::test_support::{BOARD, document, snapshot};
    use super::*;
    use boardstudio_application::Resolution;

    #[test]
    fn matrix_pins_accept_the_current_and_free_pins_for_existing_assignments() {
        let plan: ElectricalPlan = serde_json::from_value(serde_json::json!({
            "mode": "matrix", "boardId": "left", "revision": 3, "assignments": [],
            "rowPins": ["P0", "P1"], "columnPins": ["P2"], "freePins": ["P3"],
            "diagnostics": [], "fingerprint": "", "nets": [], "diodeDirection": "",
            "jumpers": [], "moduleAliases": {}, "peripherals": [], "peripheralPins": {},
            "peripheralTerminals": {}
        }))
        .expect("matrix plan fixture");
        let document = ProjectDoc::empty("fixture", "Pin assignment");
        for pin in ["P0", "P3"] {
            assert!(pin_edit_is_available(
                &document,
                &plan,
                "left",
                "row/0",
                Some(pin)
            ));
        }
        assert!(!pin_edit_is_available(
            &document,
            &plan,
            "left",
            "row/0",
            Some("P1")
        ));
        assert!(!pin_edit_is_available(
            &document,
            &plan,
            "left",
            "row/2",
            Some("P3")
        ));
        assert!(!pin_edit_is_available(
            &document, &plan, "left", "row/0", None
        ));
    }

    fn locks(document: &ProjectDoc) -> Vec<(String, String)> {
        document
            .hardware
            .iter()
            .flat_map(|hardware| &hardware.boards)
            .filter(|configuration| configuration.board_id == BOARD)
            .flat_map(|configuration| configuration.locks.clone())
            .collect()
    }

    #[test]
    fn pin_lock_and_unlock_round_trip_through_the_core_lock_map() {
        let document = document();
        let locked = propose_pin_lock(&document, BOARD, "row/0", Some("P3"))
            .expect("locking creates the board configuration");
        assert_eq!(locks(&locked), [("row/0".to_owned(), "P3".to_owned())]);

        let unlocked = propose_pin_lock(&locked, BOARD, "row/0", None)
            .expect("unlocking an existing lock proposes a document");
        assert!(locks(&unlocked).is_empty());

        assert!(
            propose_pin_lock(&unlocked, BOARD, "row/0", None).is_none(),
            "unlocking an absent lock proposes nothing"
        );
        assert!(propose_pin_lock(&document, "gone", "row/0", Some("P3")).is_none());
    }

    #[test]
    fn pins_resolver_unlocks_existing_locks_and_settles_stale_edits() {
        let locked = propose_pin_lock(&document(), BOARD, "row/0", Some("P3")).unwrap();

        let Resolution::Submit(command) =
            pins_resolver(BOARD.into(), "row/0".into(), None)(&snapshot(locked))
        else {
            panic!("unlocking an existing lock submits");
        };
        assert_eq!(command.target_ids, [BOARD]);
        assert!(
            matches!(
                pins_resolver(BOARD.into(), "row/0".into(), None)(&snapshot(document())),
                Resolution::Unchanged
            ),
            "the lock is already gone, so clearing it is the desired state (ADR-0005)"
        );
        assert!(matches!(
            pins_resolver("gone".into(), "row/0".into(), None)(&snapshot(document())),
            Resolution::Retire(_)
        ));
        assert!(
            matches!(
                pins_resolver(BOARD.into(), "row/9".into(), Some("P3".into()))(&snapshot(
                    document()
                )),
                Resolution::Retire(_)
            ),
            "a pin choice for an assignment the plan no longer has is refused"
        );
    }
}
