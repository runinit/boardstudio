//! Socket standoff and vertical stacking controls for mountable parts.
//!
//! One card per eligible board part (controllers, displays and other
//! top-interface parts): a socket selector with a custom-height field and a
//! `Stacked on` parent selector with a stack-clearance field. Every control
//! commits a [`MechanicalSettingsPatch::SetPartSocket`] or
//! [`MechanicalSettingsPatch::SetPartStackedOn`] patch; the pure helpers below
//! project rows and translate selector values so the components stay free of
//! branching logic.
use super::{Fields, MechanicalSettingsPatch, Sender};
use boardstudio_core_mechanical::mechanical::part_mounting_candidates;
use boardstudio_model::model::{PartStackSpec, ProjectDoc, SocketKind};
use boardstudio_web_ui_shared::inspector_fields::{NumericField, SelectField};
use boardstudio_web_ui_shared::inspector_primitives::DisclosureCard;
use dioxus::prelude::*;
use std::rc::Rc;

/// One mountable board part with its accepted socket and stacking values.
#[derive(Clone, PartialEq)]
pub(crate) struct PartMountingRow {
    pub(crate) part_id: String,
    pub(crate) label: String,
    pub(crate) socket: Option<SocketKind>,
    pub(crate) stacked_on: Option<PartStackSpec>,
}

/// Eligible board parts sorted deterministically by reference, then id.
pub(crate) fn part_mounting_rows(document: &ProjectDoc, board_id: &str) -> Vec<PartMountingRow> {
    let mut candidates: Vec<_> = part_mounting_candidates(document, board_id).collect();
    candidates.sort_by(|a, b| a.0.reference.cmp(&b.0.reference).then(a.0.id.cmp(&b.0.id)));
    candidates
        .into_iter()
        .map(|(part, definition)| PartMountingRow {
            part_id: part.id.clone(),
            label: format!("{} · {}", part.reference, definition.name),
            socket: part.socket_kind(),
            stacked_on: part.stacked_on(),
        })
        .collect()
}

/// Socket selector value: the presets plus a custom-height entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SocketKindChoice {
    Direct,
    MillMaxLow,
    PinHeader,
    Custom,
}

pub(crate) fn socket_options() -> Vec<(SocketKindChoice, String)> {
    vec![
        (SocketKindChoice::Direct, "Direct (0 mm)".into()),
        (
            SocketKindChoice::MillMaxLow,
            "Mill-Max low-profile (2.5 mm)".into(),
        ),
        (SocketKindChoice::PinHeader, "Pin header (5.0 mm)".into()),
        (SocketKindChoice::Custom, "Custom".into()),
    ]
}

/// Splits an accepted socket into its selector choice and height draft. An
/// unset socket solders direct; the draft carries the current standoff so
/// switching to `Custom` never jumps the resolved height.
pub(crate) fn socket_choice(socket: Option<SocketKind>) -> (SocketKindChoice, f64) {
    match socket {
        None | Some(SocketKind::Direct) => (SocketKindChoice::Direct, 0.0),
        Some(SocketKind::MillMaxLow) => (SocketKindChoice::MillMaxLow, 2.5),
        Some(SocketKind::PinHeader) => (SocketKindChoice::PinHeader, 5.0),
        Some(SocketKind::Custom { height_mm }) => (SocketKindChoice::Custom, height_mm),
    }
}

/// Translates a socket selector commit back to the stored value. `Direct`
/// clears the property: an unset socket solders direct.
pub(crate) fn socket_patch(choice: SocketKindChoice, height_mm: f64) -> Option<SocketKind> {
    match choice {
        SocketKindChoice::Direct => None,
        SocketKindChoice::MillMaxLow => Some(SocketKind::MillMaxLow),
        SocketKindChoice::PinHeader => Some(SocketKind::PinHeader),
        SocketKindChoice::Custom => Some(SocketKind::Custom { height_mm }),
    }
}

/// `Stacked on` selector options: the PCB surface plus every other eligible
/// part on the board. The empty id selects the surface.
pub(crate) fn stack_parent_options(
    rows: &[PartMountingRow],
    part_id: &str,
) -> Vec<(String, String)> {
    let mut options = vec![(String::new(), "PCB surface".to_owned())];
    options.extend(
        rows.iter()
            .filter(|row| row.part_id != part_id)
            .map(|row| (row.part_id.clone(), row.label.clone())),
    );
    options
}

/// Translates a stack-parent selector commit back to the stored spec. The
/// surface clears the property; otherwise the accepted clearance carries over.
pub(crate) fn stack_patch(parent_id: &str, clearance_z_mm: f64) -> Option<PartStackSpec> {
    (!parent_id.is_empty()).then(|| PartStackSpec {
        parent_part_id: parent_id.to_owned(),
        clearance_z_mm,
    })
}

/// Part mounting card over the board's mountable parts.
#[component]
pub(crate) fn PartMountingSection(
    rows: Rc<[PartMountingRow]>,
    editable: bool,
    send: Sender,
) -> Element {
    rsx! {
        DisclosureCard {
            title: "Part mounting",
            badge: rows.len().to_string(),
            default_open: false,
            Fields { editable,
                for row in rows.iter().cloned() {
                    PartMountingCard { key: "{row.part_id}", row: row.clone(), rows: rows.clone(), send }
                }
            }
        }
    }
}

/// Socket and stacking controls for one mountable part.
#[component]
fn PartMountingCard(row: PartMountingRow, rows: Rc<[PartMountingRow]>, send: Sender) -> Element {
    let (choice, height) = socket_choice(row.socket);
    let parent_id = row
        .stacked_on
        .as_ref()
        .map_or_else(String::new, |spec| spec.parent_part_id.clone());
    let clearance = row
        .stacked_on
        .as_ref()
        .map_or(1.0, |spec| spec.clearance_z_mm);
    rsx! {
        fieldset { class: "grid gap-2 rounded-md border border-border p-2.5",
            legend { "{row.label}" }
            SelectField::<SocketKindChoice> {
                label: "Socket standoff",
                value: choice,
                options: socket_options(),
                on_commit: {
                    let part_id = row.part_id.clone();
                    move |next| {
                        send.send(MechanicalSettingsPatch::SetPartSocket {
                            part_id: part_id.clone(),
                            socket: socket_patch(next, height),
                        })
                    }
                },
            }
            if choice == SocketKindChoice::Custom {
                NumericField {
                    label: "Socket height",
                    unit: "mm",
                    value: height,
                    min: 0.0,
                    max: 30.0,
                    step: 0.5,
                    on_commit: {
                        let part_id = row.part_id.clone();
                        move |value| {
                            send.send(MechanicalSettingsPatch::SetPartSocket {
                                part_id: part_id.clone(),
                                socket: Some(SocketKind::Custom { height_mm: value }),
                            })
                        }
                    },
                }
            }
            SelectField::<String> {
                label: "Stacked on",
                value: parent_id,
                options: stack_parent_options(&rows, &row.part_id),
                on_commit: {
                    let part_id = row.part_id.clone();
                    move |next: String| {
                        send.send(MechanicalSettingsPatch::SetPartStackedOn {
                            part_id: part_id.clone(),
                            stacked_on: stack_patch(&next, clearance),
                        })
                    }
                },
            }
            if let Some(stacked_on) = row.stacked_on.clone() {
                NumericField {
                    label: "Stack Z clearance",
                    unit: "mm",
                    value: clearance,
                    min: 0.0,
                    max: 30.0,
                    step: 0.5,
                    on_commit: {
                        let part_id = row.part_id.clone();
                        move |value| {
                            send.send(MechanicalSettingsPatch::SetPartStackedOn {
                                part_id: part_id.clone(),
                                stacked_on: Some(PartStackSpec {
                                    parent_part_id: stacked_on.parent_part_id.clone(),
                                    clearance_z_mm: value,
                                }),
                            })
                        }
                    },
                }
            }
        }
    }
}
