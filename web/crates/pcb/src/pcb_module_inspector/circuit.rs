use boardstudio_application::AcceptedSnapshot;
use boardstudio_model::model::{Board, EditOperation, ModuleDefinition, Pose2};
use boardstudio_web_ui_model::state::ComponentPlacementAction;
use boardstudio_web_ui_shared::inspector_fields::{SelectField, TOUCH_CLS};
use boardstudio_web_ui_shared::inspector_primitives::DisclosureCard;
use boardstudio_web_ui_shared::ui::button::{Button, ButtonVariant};
use dioxus::prelude::*;
use std::collections::BTreeMap;

use super::types::{InspectorInput, ModuleDraftCtx};

pub(super) fn render(
    input: &InspectorInput,
    definition: &ModuleDefinition,
    board_id: &str,
    host_board: Option<&Board>,
    ctx: ModuleDraftCtx,
    mut joins: Signal<BTreeMap<String, String>>,
    submit: impl Fn(&str, EditOperation) -> Result<AcceptedSnapshot, String> + Clone + 'static,
) -> Element {
    let document = &input.snapshot.document;
    let on_place_component = input.on_place_component;
    let mut feedback = ctx.feedback;
    let editable = ctx.editable;
    let host_nets = host_board
        .map(|board| {
            board
                .net_ids
                .iter()
                .filter_map(|id| document.nets.iter().find(|net| &net.id == id))
                .map(|net| (net.id.clone(), net.name.clone()))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let embed = {
        let source = definition.clone();
        let runtime = input.runtime.clone();
        let submit = submit.clone();
        move |_| {
            let Some(placement) = ctx.draft() else {
                return;
            };
            let result = submit(
                "embed-module-circuit",
                EditOperation::EmbedModuleCircuit {
                    id: format!("circuit/embedded-{}", runtime.operation().0),
                    definition: source.clone(),
                    host_board_id: placement.host_board_id,
                    pose: Pose2 {
                        at: placement.at,
                        rotation: placement.rotation,
                    },
                    side: placement.host_face,
                    joins: joins(),
                },
            );
            feedback.set(result.err().unwrap_or_default());
        }
    };

    rsx! {
        if let Some(circuit) = &definition.circuit {
            DisclosureCard { title: "Use circuit on PCB", default_open: true,
                p { "Creates an independent, editable copy. Choose host nets for explicit joins; other nets remain local to this copy." }
                for port in circuit.ports.keys().cloned() {
                    SelectField::<String> {
                        key: "{port}",
                        label: format!("{} joins", port.to_uppercase()),
                        aria_label: format!("Circuit {port} host net"),
                        value: "{joins.read().get(&port).cloned().unwrap_or_default()}",
                        disabled: !editable,
                        on_commit: move |net_id: String| {
                            joins.with_mut(|value| {
                                if net_id.is_empty() {
                                    value.remove(&port);
                                } else {
                                    value.insert(port.clone(), net_id);
                                }
                            });
                        },
                        options: std::iter::once((String::new(), "Separate local net".into()))
                            .chain(host_nets.iter().map(|(id, name)| (id.clone(), name.clone())))
                            .collect(),
                    }
                }
                Button { class: TOUCH_CLS, disabled: !editable, onclick: embed, "Copy circuit to PCB" }
                for circuit in document.embedded_circuits.iter().filter(|circuit| {
                    circuit.definition_id == definition.id && circuit.host_board_id == board_id
                }) {
                    div { key: "{circuit.id}",
                        span {
                            "{circuit.part_ids.len()} components · {circuit.id.rsplit('/').next().unwrap_or(&circuit.id)}"
                        }
                        Button {
                            variant: ButtonVariant::Secondary,
                            class: TOUCH_CLS,
                            aria_label: "Remove copy {circuit.id}",
                            disabled: !editable,
                            onclick: {
                                let circuit_id = circuit.id.clone();
                                let submit = submit.clone();
                                move |_| {
                                    let result = submit(
                                        "remove-embedded-circuit",
                                        EditOperation::RemoveEmbeddedCircuit {
                                            id: circuit_id.clone(),
                                        },
                                    );
                                    feedback.set(result.err().unwrap_or_default());
                                }
                            },
                            "Remove copy"
                        }
                    }
                }
            }
        }
        DisclosureCard { title: "Individual components", default_open: true,
            p { "Place available source footprints independently. Component heights and assembly completeness need separate review." }
            if let Some(circuit) = &definition.circuit {
                for (index, constituent) in definition.constituents.iter().enumerate() {
                    {
                        let source_definition = constituent.definition_id.as_ref().and_then(|id| {
                            circuit.definitions.iter().find(|source| &source.id == id).cloned()
                        });
                        let module_definition_id = definition.id.clone();
                        rsx! {
                            div { key: "{constituent.reference}-{index}",
                                div {
                                    strong { "{constituent.reference} · {constituent.name}" }
                                    small {
                                        if constituent.purchased {
                                            "Purchased assembly · footprint and external contacts only"
                                        } else {
                                            "{constituent.footprint}"
                                        }
                                    }
                                }
                                Button {
                                    variant: ButtonVariant::Secondary,
                                    class: TOUCH_CLS,
                                    disabled: !editable || source_definition.is_none(),
                                    aria_label: "Place {constituent.reference}",
                                    onclick: move |_| {
                                        if let Some(definition) = source_definition.clone() {
                                            on_place_component.call(ComponentPlacementAction::AddSourceObject {
                                                module_definition_id: module_definition_id.clone(),
                                                definition,
                                            });
                                        }
                                    },
                                    "Place"
                                }
                            }
                        }
                    }
                }
            } else {
                p { "This module has no editable component circuit source." }
            }
        }
    }
}
