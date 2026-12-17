//! Modular attachments picker: weights, badges, daughterboard bay, port
//! inserts, and side panels. Every control commits a whole-struct
//! [`MechanicalSettingsPatch::SetAttachments`] patch; the pure add/remove
//! helpers below supply valid defaults so a fresh entry never fails Core
//! validation on commit.
use super::{Fields, MechanicalSettingsPatch, Sender, next_indexed_id};
use boardstudio_model::model::{
    AttachmentSide, BadgeSpec, DaughterboardPreset, DaughterboardSpec, ModularAttachments,
    PortInsertSpec, SidePanelSpec, WeightBaySpec,
};
use boardstudio_web_ui_shared::inspector_fields::{
    NumericField, SelectField, TextCommitField, ToggleField,
};
use boardstudio_web_ui_shared::inspector_primitives::{ItemCard, PanelAccordion};
use boardstudio_web_ui_shared::ui::button::{Button, ButtonSize, ButtonVariant};
use dioxus::prelude::*;

pub(crate) fn default_weight(id: String) -> WeightBaySpec {
    WeightBaySpec {
        name: id.clone(),
        id,
        exposed: true,
        width: 40.0,
        depth: 20.0,
        thickness: 3.0,
        offset: boardstudio_model::model::Vec2 { x: 0.0, y: 0.0 },
    }
}

pub(crate) fn default_badge(id: String) -> BadgeSpec {
    BadgeSpec {
        name: id.clone(),
        id,
        side: AttachmentSide::Rear,
        width: 20.0,
        height: 10.0,
        thickness: 1.0,
        offset: boardstudio_model::model::Vec2 { x: 0.0, y: 0.0 },
    }
}

pub(crate) fn default_daughterboard(preset: DaughterboardPreset) -> DaughterboardSpec {
    DaughterboardSpec {
        id: "db1".into(),
        preset,
        width: 36.0,
        depth: 20.0,
        thickness: 1.6,
        offset: boardstudio_model::model::Vec2 { x: 0.0, y: 0.0 },
    }
}

pub(crate) fn default_port_insert(id: String, port_id: String) -> PortInsertSpec {
    PortInsertSpec {
        id,
        port_id,
        width: 14.0,
        height: 7.0,
        depth: 4.0,
    }
}

pub(crate) fn default_side_panel(id: String) -> SidePanelSpec {
    SidePanelSpec {
        name: id.clone(),
        id,
        side: AttachmentSide::Rear,
        thickness: 1.5,
        inset: 2.0,
    }
}

pub(crate) fn add_weight(attachments: &ModularAttachments) -> ModularAttachments {
    let mut next = attachments.clone();
    let id = next_indexed_id("weight", &next.weights, |entry| &entry.id);
    next.weights.push(default_weight(id));
    next
}

pub(crate) fn remove_weight(attachments: &ModularAttachments, id: &str) -> ModularAttachments {
    let mut next = attachments.clone();
    next.weights.retain(|entry| entry.id != id);
    next
}

pub(crate) fn add_badge(attachments: &ModularAttachments) -> ModularAttachments {
    let mut next = attachments.clone();
    let id = next_indexed_id("badge", &next.badges, |entry| &entry.id);
    next.badges.push(default_badge(id));
    next
}

pub(crate) fn remove_badge(attachments: &ModularAttachments, id: &str) -> ModularAttachments {
    let mut next = attachments.clone();
    next.badges.retain(|entry| entry.id != id);
    next
}

/// Select the daughterboard preset, keeping the current bay dimensions when a
/// bay already exists so switching presets never discards edits.
pub(crate) fn set_daughterboard_preset(
    attachments: &ModularAttachments,
    preset: Option<DaughterboardPreset>,
) -> ModularAttachments {
    let mut next = attachments.clone();
    next.daughterboard = preset.map(|preset| {
        let mut spec = next
            .daughterboard
            .clone()
            .unwrap_or_else(|| default_daughterboard(preset));
        spec.preset = preset;
        spec
    });
    next
}

pub(crate) fn add_port_insert(
    attachments: &ModularAttachments,
    port_id: String,
) -> ModularAttachments {
    let mut next = attachments.clone();
    let id = next_indexed_id("insert", &next.port_inserts, |entry| &entry.id);
    next.port_inserts.push(default_port_insert(id, port_id));
    next
}

pub(crate) fn remove_port_insert(attachments: &ModularAttachments, id: &str) -> ModularAttachments {
    let mut next = attachments.clone();
    next.port_inserts.retain(|entry| entry.id != id);
    next
}

pub(crate) fn add_side_panel(attachments: &ModularAttachments) -> ModularAttachments {
    let mut next = attachments.clone();
    let id = next_indexed_id("panel", &next.side_panels, |entry| &entry.id);
    next.side_panels.push(default_side_panel(id));
    next
}

pub(crate) fn remove_side_panel(attachments: &ModularAttachments, id: &str) -> ModularAttachments {
    let mut next = attachments.clone();
    next.side_panels.retain(|entry| entry.id != id);
    next
}

pub(crate) fn attachment_count(attachments: &ModularAttachments) -> usize {
    attachments.weights.len()
        + attachments.badges.len()
        + usize::from(attachments.daughterboard.is_some())
        + attachments.port_inserts.len()
        + attachments.side_panels.len()
}

fn side_options() -> Vec<(AttachmentSide, String)> {
    vec![
        (AttachmentSide::Top, "Top".into()),
        (AttachmentSide::Bottom, "Bottom".into()),
        (AttachmentSide::Front, "Front".into()),
        (AttachmentSide::Rear, "Rear".into()),
        (AttachmentSide::Left, "Left".into()),
        (AttachmentSide::Right, "Right".into()),
    ]
}

fn preset_options() -> Vec<(Option<DaughterboardPreset>, String)> {
    vec![
        (None, "None".into()),
        (Some(DaughterboardPreset::UnifiedC3), "Unified C3".into()),
        (Some(DaughterboardPreset::UnifiedS1), "Unified S1".into()),
        (Some(DaughterboardPreset::UnifiedC5), "Unified C5".into()),
        (Some(DaughterboardPreset::Custom), "Custom".into()),
    ]
}

fn commit_target<T, V: 'static>(
    send: Sender,
    attachments: &ModularAttachments,
    mut select: impl FnMut(&mut ModularAttachments) -> Option<&mut T> + 'static,
    mut apply: impl FnMut(&mut T, V) + 'static,
) -> impl FnMut(V) + 'static {
    send.commit_mapped(
        attachments,
        move |next, value| {
            if let Some(entry) = select(next) {
                apply(entry, value);
            }
        },
        MechanicalSettingsPatch::SetAttachments,
    )
}

fn field_commit<T, V: 'static>(
    send: Sender,
    attachments: &ModularAttachments,
    id: &str,
    mut items: impl FnMut(&mut ModularAttachments) -> &mut Vec<T> + 'static,
    mut item_id: impl FnMut(&T) -> &str + 'static,
    apply: impl FnMut(&mut T, V) + 'static,
) -> impl FnMut(V) + 'static {
    let id = id.to_owned();
    commit_target(
        send,
        attachments,
        move |next| items(next).iter_mut().find(|entry| item_id(entry) == id),
        apply,
    )
}

#[component]
fn OffsetXYFields(
    offset: boardstudio_model::model::Vec2,
    on_x: EventHandler<f64>,
    on_y: EventHandler<f64>,
) -> Element {
    rsx! {
        div { class: "od-field-row",
            NumericField {
                label: "Offset X",
                unit: "mm",
                value: offset.x,
                min: -100.0,
                max: 100.0,
                step: 0.5,
                on_commit: move |value| on_x.call(value),
            }
            NumericField {
                label: "Offset Y",
                unit: "mm",
                value: offset.y,
                min: -100.0,
                max: 100.0,
                step: 0.5,
                on_commit: move |value| on_y.call(value),
            }
        }
    }
}

/// Collapsed modular-attachments card. `port_options` carries the `(port_id,
/// label)` pairs a new insert can wrap: automatic part ports plus the
/// daughterboard USB-C corridor when a bay is configured.
#[component]
pub(crate) fn AttachmentsSection(
    attachments: ModularAttachments,
    port_options: Vec<(String, String)>,
    editable: bool,
    send: Sender,
) -> Element {
    let count = attachment_count(&attachments);
    rsx! {
        PanelAccordion {
            title: "Modular attachments".to_owned(),
            summary: (count == 0).then(|| "None".to_owned()),
            badge: (count > 0).then(|| format!("{count} active")),
            default_open: false,
            Fields { editable,
                h4 { "Underside weights" }
                for (index, weight) in attachments.weights.iter().cloned().enumerate() {
                    ItemCard { key: "{weight.id}", title: format!("Weight {} · {}", index + 1, weight.id),
                        TextCommitField {
                            label: "Name",
                            value: weight.name.clone(),
                            on_commit: field_commit(send, &attachments, &weight.id, |a| &mut a.weights, |e| &e.id, |e, name| e.name = name),
                        }
                        NumericField {
                            label: "Width",
                            unit: "mm",
                            value: weight.width,
                            min: 1.0,
                            max: 200.0,
                            step: 0.5,
                            on_commit: field_commit(send, &attachments, &weight.id, |a| &mut a.weights, |e| &e.id, |e, value| e.width = value),
                        }
                        NumericField {
                            label: "Depth",
                            unit: "mm",
                            value: weight.depth,
                            min: 1.0,
                            max: 200.0,
                            step: 0.5,
                            on_commit: field_commit(send, &attachments, &weight.id, |a| &mut a.weights, |e| &e.id, |e, value| e.depth = value),
                        }
                        NumericField {
                            label: "Thickness",
                            unit: "mm",
                            value: weight.thickness,
                            min: 0.5,
                            max: 20.0,
                            step: 0.1,
                            on_commit: field_commit(send, &attachments, &weight.id, |a| &mut a.weights, |e| &e.id, |e, value| e.thickness = value),
                        }
                        OffsetXYFields {
                            offset: weight.offset,
                            on_x: field_commit(send, &attachments, &weight.id, |a| &mut a.weights, |e| &e.id, |e, value| e.offset.x = value),
                            on_y: field_commit(send, &attachments, &weight.id, |a| &mut a.weights, |e| &e.id, |e, value| e.offset.y = value),
                        }
                        ToggleField {
                            label: "Exposed underside",
                            checked: weight.exposed,
                            on_commit: field_commit(send, &attachments, &weight.id, |a| &mut a.weights, |e| &e.id, |e, exposed| e.exposed = exposed),
                        }
                        Button {
                            variant: ButtonVariant::Ghost,
                            size: ButtonSize::Sm,
                            aria_label: "Remove weight {index + 1}",
                            onclick: {
                                let (attachments, id) = (attachments.clone(), weight.id.clone());
                                move |_| send.send(MechanicalSettingsPatch::SetAttachments(remove_weight(&attachments, &id)))
                            },
                            "Remove"
                        }
                    }
                }
                Button {
                    variant: ButtonVariant::Secondary,
                    onclick: {
                        let attachments = attachments.clone();
                        move |_| send.send(MechanicalSettingsPatch::SetAttachments(add_weight(&attachments)))
                    },
                    "Add weight"
                }

                h4 { "Badges" }
                for (index, badge) in attachments.badges.iter().cloned().enumerate() {
                    ItemCard { key: "{badge.id}", title: format!("Badge {} · {}", index + 1, badge.id),
                        TextCommitField {
                            label: "Name",
                            value: badge.name.clone(),
                            on_commit: field_commit(send, &attachments, &badge.id, |a| &mut a.badges, |e| &e.id, |e, name| e.name = name),
                        }
                        SelectField::<AttachmentSide> {
                            label: "Side",
                            value: badge.side,
                            options: side_options(),
                            on_commit: field_commit(send, &attachments, &badge.id, |a| &mut a.badges, |e| &e.id, |e, side| e.side = side),
                        }
                        NumericField {
                            label: "Width",
                            unit: "mm",
                            value: badge.width,
                            min: 1.0,
                            max: 200.0,
                            step: 0.5,
                            on_commit: field_commit(send, &attachments, &badge.id, |a| &mut a.badges, |e| &e.id, |e, value| e.width = value),
                        }
                        NumericField {
                            label: "Height",
                            unit: "mm",
                            value: badge.height,
                            min: 1.0,
                            max: 200.0,
                            step: 0.5,
                            on_commit: field_commit(send, &attachments, &badge.id, |a| &mut a.badges, |e| &e.id, |e, value| e.height = value),
                        }
                        NumericField {
                            label: "Thickness",
                            unit: "mm",
                            value: badge.thickness,
                            min: 0.2,
                            max: 10.0,
                            step: 0.1,
                            on_commit: field_commit(send, &attachments, &badge.id, |a| &mut a.badges, |e| &e.id, |e, value| e.thickness = value),
                        }
                        OffsetXYFields {
                            offset: badge.offset,
                            on_x: field_commit(send, &attachments, &badge.id, |a| &mut a.badges, |e| &e.id, |e, value| e.offset.x = value),
                            on_y: field_commit(send, &attachments, &badge.id, |a| &mut a.badges, |e| &e.id, |e, value| e.offset.y = value),
                        }
                        Button {
                            variant: ButtonVariant::Ghost,
                            size: ButtonSize::Sm,
                            aria_label: "Remove badge {index + 1}",
                            onclick: {
                                let (attachments, id) = (attachments.clone(), badge.id.clone());
                                move |_| send.send(MechanicalSettingsPatch::SetAttachments(remove_badge(&attachments, &id)))
                            },
                            "Remove"
                        }
                    }
                }
                Button {
                    variant: ButtonVariant::Secondary,
                    onclick: {
                        let attachments = attachments.clone();
                        move |_| send.send(MechanicalSettingsPatch::SetAttachments(add_badge(&attachments)))
                    },
                    "Add badge"
                }

                h4 { "Daughterboard bay" }
                SelectField::<Option<DaughterboardPreset>> {
                    label: "Daughterboard preset",
                    value: attachments.daughterboard.as_ref().map(|spec| spec.preset),
                    options: preset_options(),
                    on_commit: {
                        let attachments = attachments.clone();
                        move |preset| send.send(MechanicalSettingsPatch::SetAttachments(set_daughterboard_preset(&attachments, preset)))
                    },
                }
                if let Some(spec) = attachments.daughterboard.clone() {
                    NumericField {
                        label: "Width",
                        unit: "mm",
                        value: spec.width,
                        min: 1.0,
                        max: 200.0,
                        step: 0.5,
                        on_commit: commit_target(send, &attachments, |a| a.daughterboard.as_mut(), |e, value| e.width = value),
                    }
                    NumericField {
                        label: "Depth",
                        unit: "mm",
                        value: spec.depth,
                        min: 1.0,
                        max: 200.0,
                        step: 0.5,
                        on_commit: commit_target(send, &attachments, |a| a.daughterboard.as_mut(), |e, value| e.depth = value),
                    }
                    NumericField {
                        label: "Thickness",
                        unit: "mm",
                        value: spec.thickness,
                        min: 0.2,
                        max: 10.0,
                        step: 0.1,
                        on_commit: commit_target(send, &attachments, |a| a.daughterboard.as_mut(), |e, value| e.thickness = value),
                    }
                    OffsetXYFields {
                        offset: spec.offset,
                        on_x: commit_target(send, &attachments, |a| a.daughterboard.as_mut(), |e, value| e.offset.x = value),
                        on_y: commit_target(send, &attachments, |a| a.daughterboard.as_mut(), |e, value| e.offset.y = value),
                    }
                }

                h4 { "Port inserts" }
                for (index, insert) in attachments.port_inserts.iter().cloned().enumerate() {
                    ItemCard { key: "{insert.id}", title: format!("Insert {} · {}", index + 1, insert.id),
                        SelectField::<String> {
                            label: "Port",
                            value: insert.port_id.clone(),
                            placeholder: "Select a port",
                            options: port_options.clone(),
                            on_commit: field_commit(send, &attachments, &insert.id, |a| &mut a.port_inserts, |e| &e.id, |e, port_id| e.port_id = port_id),
                        }
                        NumericField {
                            label: "Width",
                            unit: "mm",
                            value: insert.width,
                            min: 1.0,
                            max: 60.0,
                            step: 0.1,
                            on_commit: field_commit(send, &attachments, &insert.id, |a| &mut a.port_inserts, |e| &e.id, |e, value| e.width = value),
                        }
                        NumericField {
                            label: "Height",
                            unit: "mm",
                            value: insert.height,
                            min: 1.0,
                            max: 30.0,
                            step: 0.1,
                            on_commit: field_commit(send, &attachments, &insert.id, |a| &mut a.port_inserts, |e| &e.id, |e, value| e.height = value),
                        }
                        NumericField {
                            label: "Depth",
                            unit: "mm",
                            value: insert.depth,
                            min: 0.5,
                            max: 30.0,
                            step: 0.1,
                            on_commit: field_commit(send, &attachments, &insert.id, |a| &mut a.port_inserts, |e| &e.id, |e, value| e.depth = value),
                        }
                        Button {
                            variant: ButtonVariant::Ghost,
                            size: ButtonSize::Sm,
                            aria_label: "Remove insert {index + 1}",
                            onclick: {
                                let (attachments, id) = (attachments.clone(), insert.id.clone());
                                move |_| send.send(MechanicalSettingsPatch::SetAttachments(remove_port_insert(&attachments, &id)))
                            },
                            "Remove"
                        }
                    }
                }
                Button {
                    variant: ButtonVariant::Secondary,
                    disabled: port_options.is_empty(),
                    onclick: {
                        let (attachments, port_options) = (attachments.clone(), port_options.clone());
                        move |_| {
                            if let Some((port_id, _)) = port_options.first() {
                                send.send(MechanicalSettingsPatch::SetAttachments(add_port_insert(&attachments, port_id.clone())));
                            }
                        }
                    },
                    "Add insert"
                }

                h4 { "Side panels" }
                for (index, panel) in attachments.side_panels.iter().cloned().enumerate() {
                    ItemCard { key: "{panel.id}", title: format!("Panel {} · {}", index + 1, panel.id),
                        TextCommitField {
                            label: "Name",
                            value: panel.name.clone(),
                            on_commit: field_commit(send, &attachments, &panel.id, |a| &mut a.side_panels, |e| &e.id, |e, name| e.name = name),
                        }
                        SelectField::<AttachmentSide> {
                            label: "Side",
                            value: panel.side,
                            options: side_options(),
                            on_commit: field_commit(send, &attachments, &panel.id, |a| &mut a.side_panels, |e| &e.id, |e, side| e.side = side),
                        }
                        NumericField {
                            label: "Thickness",
                            unit: "mm",
                            value: panel.thickness,
                            min: 0.2,
                            max: 10.0,
                            step: 0.1,
                            on_commit: field_commit(send, &attachments, &panel.id, |a| &mut a.side_panels, |e| &e.id, |e, value| e.thickness = value),
                        }
                        NumericField {
                            label: "Inset",
                            unit: "mm",
                            value: panel.inset,
                            min: 0.0,
                            max: 40.0,
                            step: 0.1,
                            on_commit: field_commit(send, &attachments, &panel.id, |a| &mut a.side_panels, |e| &e.id, |e, value| e.inset = value),
                        }
                        Button {
                            variant: ButtonVariant::Ghost,
                            size: ButtonSize::Sm,
                            aria_label: "Remove panel {index + 1}",
                            onclick: {
                                let (attachments, id) = (attachments.clone(), panel.id.clone());
                                move |_| send.send(MechanicalSettingsPatch::SetAttachments(remove_side_panel(&attachments, &id)))
                            },
                            "Remove"
                        }
                    }
                }
                Button {
                    variant: ButtonVariant::Secondary,
                    onclick: {
                        let attachments = attachments.clone();
                        move |_| send.send(MechanicalSettingsPatch::SetAttachments(add_side_panel(&attachments)))
                    },
                    "Add side panel"
                }
            }
        }
    }
}
