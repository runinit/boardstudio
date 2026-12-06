use super::types::{ModuleDraftCtx, SupportDraft, vik_signals};
use boardstudio_model::model::{
    MechanicalPcbHole, ModuleAttachment, ModuleConnection, ModuleDefinition, ModuleSupport,
    ModuleSupportGeometry, MountedModule, ProjectDoc, Side, VikRole, VikSignal,
};
use boardstudio_web_ui_shared::inspector_fields::{
    NumericField, SelectField, TOUCH_CLS, TextCommitField, ToggleField,
};
use boardstudio_web_ui_shared::inspector_primitives::DisclosureCard;
use boardstudio_web_ui_shared::ui::button::{Button, ButtonVariant};
use dioxus::prelude::*;
use std::collections::BTreeMap;

pub(super) struct VikSectionInput {
    pub(super) connectors: Vec<(String, String)>,
    pub(super) automatic_connector_id: String,
    pub(super) automatic_connector_can_be_created: bool,
    pub(super) default_module_port_id: String,
    pub(super) module_ports: Vec<String>,
}

pub(super) struct SupportsSectionInput {
    pub(super) support_section: &'static str,
    pub(super) support_kind: &'static str,
    pub(super) source_mounts: Vec<MechanicalPcbHole>,
    pub(super) resolved_supports: Vec<ModuleSupportGeometry>,
    pub(super) support_draft: Signal<SupportDraft>,
}

pub(super) fn render_placement_fields(
    ctx: ModuleDraftCtx,
    draft: &MountedModule,
    document: &ProjectDoc,
) -> Element {
    let editable = ctx.editable;
    let instances = document
        .hardware
        .as_ref()
        .map(|hardware| hardware.instances.clone())
        .unwrap_or_default();
    let instance_options: Vec<_> = instances
        .iter()
        .filter(|instance| instance.board_id == draft.host_board_id)
        .map(|instance| (instance.id.clone(), instance.name.clone()))
        .collect();
    rsx! {
        SelectField::<String> {
            label: "Host board",
            aria_label: "Module host board",
            value: "{draft.host_board_id}",
            disabled: !editable,
            on_commit: move |next: String| {
                ctx.edit(|value| {
                    value.host_board_id = next.clone();
                    if value.host_instance_id.as_ref().is_some_and(|id| {
                        !instances
                            .iter()
                            .any(|instance| instance.id == *id && instance.board_id == next)
                    }) {
                        value.host_instance_id = None;
                    }
                });
            },
            options: document.boards
                .iter()
                .map(|board| (board.id.clone(), board.name.clone()))
                .collect(),
        }
        SelectField::<String> {
            label: "Physical instance",
            aria_label: "Module physical instance",
            value: "{draft.host_instance_id.clone().unwrap_or_default()}",
            disabled: !editable,
            on_commit: move |id: String| {
                ctx.edit(|value| value.host_instance_id = (!id.is_empty()).then_some(id));
            },
            options: std::iter::once((String::new(), "Board-wide".into()))
                .chain(instance_options)
                .collect(),
        }
        SelectField::<Side> {
            label: "Mounted face",
            aria_label: "Module host face",
            value: draft.host_face.clone(),
            disabled: !editable,
            on_commit: move |next| ctx.edit(|value| value.host_face = next),
            options: vec![(Side::Front, "Front".into()), (Side::Back, "Back".into())],
        }
        SelectField::<Side> {
            label: "Facing face",
            aria_label: "Module facing face",
            value: draft.facing_face.clone(),
            disabled: !editable,
            on_commit: move |next| ctx.edit(|value| value.facing_face = next),
            options: vec![(Side::Front, "Front".into()), (Side::Back, "Back".into())],
        }
        for (label, value, minimum, field) in [
            ("X (mm)", draft.at.x, None, 0u8),
            ("Y (mm)", draft.at.y, None, 1u8),
            ("Yaw (degrees)", draft.rotation, None, 2u8),
            ("Gap (mm)", draft.gap, Some(0.0), 3u8),
        ] {
            NumericField {
                key: "{label}",
                label,
                value,
                min: minimum,
                disabled_reason: (!editable).then(|| "Module is read-only".to_owned()),
                on_commit: move |number| {
                    ctx.edit(|value| match field {
                        0 => value.at.x = number,
                        1 => value.at.y = number,
                        2 => value.rotation = number,
                        _ => value.gap = number,
                    })
                },
            }
        }
        SelectField::<ModuleAttachment> {
            label: "Attachment",
            aria_label: "Module attachment",
            value: draft.attachment,
            disabled: !editable,
            on_commit: move |next| ctx.edit(|value| value.attachment = next),
            options: vec![
                (ModuleAttachment::Board, "Board".into()),
                (ModuleAttachment::Case, "Case".into()),
            ],
        }
        NumericField {
            label: "Extra service clearance (mm)",
            aria_label: "Module service clearance",
            value: draft.service_clearance,
            min: Some(0.0),
            step: Some(0.1),
            disabled_reason: (!editable).then(|| "Module is read-only".to_owned()),
            on_commit: move |number| ctx.edit(|value| value.service_clearance = number),
        }
    }
}

pub(super) fn render_supports_section(
    ctx: ModuleDraftCtx,
    draft: &MountedModule,
    input: SupportsSectionInput,
) -> Element {
    let SupportsSectionInput {
        support_section,
        support_kind,
        source_mounts,
        resolved_supports,
        mut support_draft,
    } = input;
    let editable = ctx.editable;
    let mut feedback = ctx.feedback;
    let has_source_mounts = !source_mounts.is_empty();
    let add_source_mounts = source_mounts.clone();

    rsx! {
        section {
            class: "grid gap-2 min-w-0 p-2.5 border border-border rounded-md bg-card [&_h3]:m-0 [&_h3]:text-xs [&_h3]:text-foreground",
            "aria-label": "{support_section}",
            h3 { "{support_section}" }
            p { "Choose a source PCB hole and enter designer-selected ring dimensions. Z and height are module-midplane millimetres; these values are not vendor specifications." }
            for (index, support) in draft.mount_supports.iter().enumerate() {
                div {
                    key: "{support.mount_id}",
                    class: "flex items-center justify-between gap-2 py-1.5 border-b border-border text-foreground text-xs [&_button]:flex-none",
                    span { "{support.mount_id} · OD {support.outer_diameter} / ID {support.hole_diameter} · Z {support.z} · height {support.height} mm" }
                    Button {
                        variant: ButtonVariant::Secondary,
                        class: TOUCH_CLS,
                        disabled: !editable,
                        aria_label: "Remove support {support.mount_id}",
                        onclick: move |_| {
                            ctx.edit(|value| {
                                value.mount_supports.remove(index);
                            });
                        },
                        "Remove"
                    }
                }
            }
            if !resolved_supports.is_empty() {
                div {
                    class: "p-2 border-l-2 border-primary bg-canvas [&_strong]:block [&_strong]:mb-1 [&_strong]:text-foreground [&_strong]:text-xs",
                    "aria-label": "Resolved support geometry",
                    strong { "Resolved {support_section}" }
                    for (index, support) in resolved_supports.iter().enumerate() {
                        p { key: "{support.mount_id}-{index}", "{support.mount_id} · center {support.at.x:.2}, {support.at.y:.2} mm · OD {support.outer_diameter:.2} / ID {support.hole_diameter:.2} mm · Z {support.z:.2} · height {support.height:.2} mm" }
                    }
                }
            }
            SelectField::<String> {
                label: "Source mounting hole",
                aria_label: "Support source mounting hole",
                value: "{support_draft().mount_id}",
                disabled: !editable || !has_source_mounts,
                on_commit: move |next: String| support_draft.with_mut(|value| value.mount_id = next),
                options: std::iter::once((String::new(), "Choose module hole…".into()))
                    .chain(source_mounts.iter().map(|mount| {
                        (
                            mount.source_id.clone(),
                            format!("{} · source drill {} mm", mount.source_id, mount.diameter),
                        )
                    }))
                    .collect(),
            }
            div { class: "grid grid-cols-2 gap-2",
                for (label, aria, value, field) in [
                    ("Outer diameter (mm)", "Support outer diameter", support_draft().outer_diameter, 0u8),
                    ("Hole diameter (mm)", "Support hole diameter", support_draft().hole_diameter, 1u8),
                    ("Z from midplane (mm)", "Support Z from midplane", support_draft().z, 2u8),
                    ("Ring height (mm)", "Support ring height", support_draft().height, 3u8),
                ] {
                    NumericField {
                        key: "{label}",
                        label,
                        aria_label: aria,
                        step: Some(0.1),
                        value: value.unwrap_or_default(),
                        mixed: value.is_none(),
                        placeholder: "Enter a dimension",
                        disabled_reason: (!editable).then(|| "Module is read-only".to_owned()),
                        on_commit: move |number: f64| {
                            support_draft.with_mut(|draft| match field {
                                0 => draft.outer_diameter = Some(number),
                                1 => draft.hole_diameter = Some(number),
                                2 => draft.z = Some(number),
                                _ => draft.height = Some(number),
                            });
                        },
                    }
                }
            }
            Button {
                variant: ButtonVariant::Secondary,
                class: TOUCH_CLS,
                disabled: !editable || !has_source_mounts,
                onclick: move |_| {
                    let fields = support_draft().clone();
                    let source_mount = add_source_mounts.iter().find(|mount| mount.source_id == fields.mount_id);
                    let Some(mount) = source_mount else {
                        feedback.set("Choose a source mounting hole before adding a support.".into());
                        return;
                    };
                    let (Some(outer_diameter), Some(hole_diameter), Some(z), Some(height)) =
                        (fields.outer_diameter, fields.hole_diameter, fields.z, fields.height)
                    else {
                        feedback.set("Enter finite support dimensions before adding a support.".into());
                        return;
                    };
                    if ![outer_diameter, hole_diameter, z, height].iter().all(|number| number.is_finite())
                        || outer_diameter <= hole_diameter
                        || hole_diameter < mount.diameter
                        || height <= 0.0
                    {
                        feedback.set("Support dimensions must be finite; outer diameter must exceed the hole, the hole must clear the source drill, and height must be positive.".into());
                        return;
                    }
                    if ctx.draft().is_some_and(|draft| {
                        draft.mount_supports.iter().any(|support| support.mount_id == mount.source_id)
                    }) {
                        feedback.set("This source mounting hole already has a support. Remove it before adding another.".into());
                        return;
                    }
                    ctx.edit(|value| {
                        value.mount_supports.push(ModuleSupport {
                            mount_id: mount.source_id.clone(),
                            outer_diameter,
                            hole_diameter,
                            z,
                            height,
                        });
                    });
                    support_draft.set(SupportDraft::default());
                    feedback.set(String::new());
                },
                "Add specified {support_kind}"
            }
            if !has_source_mounts {
                p { "This module snapshot has no source mounting holes for support placement." }
            }
        }
    }
}

pub(super) fn render_vik_section(
    ctx: ModuleDraftCtx,
    draft: &MountedModule,
    input: VikSectionInput,
) -> Element {
    let VikSectionInput {
        connectors,
        automatic_connector_id,
        automatic_connector_can_be_created,
        default_module_port_id,
        module_ports,
    } = input;
    let editable = ctx.editable;
    let has_connectors = !connectors.is_empty();
    let automatic_connector_id_for_toggle = automatic_connector_id.clone();

    rsx! {
        DisclosureCard { title: "VIK connection", default_open: true,
            ToggleField {
                label: "Assign host connection",
                checked: draft.connection.is_some(),
                disabled_reason: (!editable).then(|| "Module is read-only".to_owned()),
                on_commit: move |checked| {
                    if checked {
                        ctx.edit(|value| {
                            value.connection = Some(ModuleConnection {
                                host_connector_part_id: if !has_connectors
                                    && automatic_connector_can_be_created
                                {
                                    automatic_connector_id_for_toggle.clone()
                                } else {
                                    String::new()
                                },
                                module_port_id: default_module_port_id.clone(),
                                bus_id: format!("vik/{}", value.id),
                                assignments: BTreeMap::new(),
                                cable_type: "type-a-12-0.5".into(),
                                supply_current_ma: None,
                                rail_voltages: BTreeMap::new(),
                                upstream_module_id: None,
                                upstream_port_id: None,
                            });
                        });
                    } else {
                        ctx.edit(|value| value.connection = None);
                    }
                }
            }
            if let Some(connection) = &draft.connection {
                SelectField::<String> {
                    label: "Host connector",
                    aria_label: "Module host connector",
                    value: "{connection.host_connector_part_id}",
                    disabled: !editable,
                    on_commit: move |next: String| {
                        ctx.edit(|value| {
                            if let Some(connection) = &mut value.connection {
                                connection.host_connector_part_id = next;
                            }
                        });
                    },
                    options: std::iter::once((String::new(), "Select VIK host connector".into()))
                        .chain(
                            (connectors.is_empty() && automatic_connector_can_be_created).then(|| {
                                (
                                    automatic_connector_id.clone(),
                                    "Add source-backed horizontal VIK connector beside module"
                                        .into(),
                                )
                            }),
                        )
                        .chain(
                            connectors
                                .iter()
                                .map(|(id, reference)| (id.clone(), reference.clone())),
                        )
                        .collect(),
                }
                if connectors.is_empty() {
                    if automatic_connector_can_be_created {
                        p { "No source-backed host-role VIK connector is present on this board. Add one before saving a connected placement." }
                    } else {
                        p { "The automatic connector ID is already used by a part outside this board. Choose a valid host connector or clear the connection." }
                    }
                }
                SelectField::<String> {
                    label: "Module port",
                    aria_label: "Module input port",
                    value: "{connection.module_port_id}",
                    disabled: !editable,
                    on_commit: move |next: String| {
                        ctx.edit(|value| {
                            if let Some(connection) = &mut value.connection {
                                connection.module_port_id = next;
                            }
                        });
                    },
                    options: module_ports
                        .into_iter()
                        .map(|id| (id.clone(), id))
                        .collect(),
                }
                TextCommitField {
                    label: "Bus name",
                    aria_label: "Module bus name",
                    value: "{connection.bus_id}",
                    disabled_reason: (!editable).then(|| "Module is read-only".to_owned()),
                    on_commit: move |name| {
                        ctx.edit(|value| {
                            if let Some(connection) = &mut value.connection {
                                connection.bus_id = name;
                            }
                        });
                    }
                }
                p { "12 contacts · 0.5 mm pitch · Type A cable · 3.3 V logic. Enter actual MCU terminals; shared buses are checked by their wiring." }
                div {
                    for (signal, label) in vik_signals() {
                        ClearableVikText {
                            key: "{label}",
                            label: label.to_owned(),
                            aria_label: format!("VIK {label} terminal"),
                            value: connection.assignments.get(&signal).cloned().unwrap_or_default(),
                            editable,
                            has_value: connection.assignments.contains_key(&signal),
                            clear_label: format!("Clear {label} terminal"),
                            on_commit: move |terminal| {
                                ctx.edit(|value| {
                                    if let Some(connection) = &mut value.connection {
                                        connection.assignments.insert(signal, terminal);
                                    }
                                });
                            },
                            on_clear: move |_| {
                                ctx.edit(|value| {
                                    if let Some(connection) = &mut value.connection {
                                        connection.assignments.remove(&signal);
                                    }
                                });
                            },
                        }
                    }
                }
                div {
                    for (signal, label) in [
                        (VikSignal::V3v3, "3.3V supply"),
                        (VikSignal::V5, "5V supply"),
                        (VikSignal::Gnd, "Ground"),
                    ] {
                        ClearableVikNumber {
                            key: "{label}",
                            label: format!("{label} · V"),
                            aria_label: format!("VIK {label} voltage"),
                            value: connection.rail_voltages.get(&signal).copied(),
                            editable,
                            step: 0.1,
                            clear_label: format!("Clear {label} voltage"),
                            on_commit: move |number| {
                                ctx.edit(|module| {
                                    if let Some(connection) = &mut module.connection {
                                        connection.rail_voltages.insert(signal, number);
                                    }
                                });
                            },
                            on_clear: move |_| {
                                ctx.edit(|module| {
                                    if let Some(connection) = &mut module.connection {
                                        connection.rail_voltages.remove(&signal);
                                    }
                                });
                            },
                        }
                    }
                }
                ClearableVikNumber {
                    label: "Supply budget · mA".to_owned(),
                    aria_label: "VIK supply current budget".to_owned(),
                    value: connection.supply_current_ma,
                    editable,
                    min: Some(0.0),
                    step: 1.0,
                    clear_label: "Clear supply budget".to_owned(),
                    on_commit: move |number| {
                        ctx.edit(|module| {
                            if let Some(connection) = &mut module.connection {
                                connection.supply_current_ma = Some(number);
                            }
                        });
                    },
                    on_clear: move |_| {
                        ctx.edit(|module| {
                            if let Some(connection) = &mut module.connection {
                                connection.supply_current_ma = None;
                            }
                        });
                    },
                }
            }
        }
    }
}

pub(super) fn module_ports(definition: &ModuleDefinition) -> Vec<String> {
    definition
        .interfaces
        .iter()
        .filter(|port| port.role == VikRole::Module)
        .map(|port| port.id.clone())
        .collect()
}

/// Text VIK row with its conditional clear button (signal terminals).
#[component]
fn ClearableVikText(
    label: String,
    aria_label: String,
    value: String,
    editable: bool,
    has_value: bool,
    clear_label: String,
    on_commit: EventHandler<String>,
    on_clear: EventHandler<()>,
) -> Element {
    rsx! {
        TextCommitField {
            label,
            aria_label,
            value,
            disabled_reason: (!editable).then(|| "Module is read-only".to_owned()),
            on_commit: move |terminal: String| on_commit.call(terminal),
        }
        if has_value {
            Button { disabled: !editable, onclick: move |_| on_clear.call(()), "{clear_label}" }
        }
    }
}

/// Numeric VIK row with its conditional clear button (rail voltages, supply).
#[component]
fn ClearableVikNumber(
    label: String,
    aria_label: String,
    value: Option<f64>,
    editable: bool,
    #[props(default)] min: Option<f64>,
    step: f64,
    clear_label: String,
    on_commit: EventHandler<f64>,
    on_clear: EventHandler<()>,
) -> Element {
    rsx! {
        NumericField {
            label,
            aria_label,
            value: value.unwrap_or_default(),
            mixed: value.is_none(),
            placeholder: "Unset",
            min,
            step: Some(step),
            disabled_reason: (!editable).then(|| "Module is read-only".to_owned()),
            on_commit: move |number| on_commit.call(number),
        }
        if value.is_some() {
            Button { disabled: !editable, onclick: move |_| on_clear.call(()), "{clear_label}" }
        }
    }
}
