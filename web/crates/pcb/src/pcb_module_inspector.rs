//! Private editor for the placement of one accepted mounted-module instance.
//! Module source definitions and their footprint/circuit ownership remain untouched.

mod sections;
mod types;

pub use types::InspectorInput;

use crate::connector_admission::{
    ConnectorAdmission, connector_admission, host_connector_is_on_board,
};
use boardstudio_application::{AcceptedSnapshot, Scope};
use boardstudio_model::model::{EditOperation, ModuleAttachment, MountedModule, VikRole};
use boardstudio_web_catalogue::module_index::load_horizontal_host_connector_definition;
use boardstudio_web_ui_model::{state::ComponentPlacementAction, tree::ScopedTreeContext};
use boardstudio_web_ui_shared::inspector_fields::{TOUCH_CLS, ToggleField};
use boardstudio_web_ui_shared::ui::alert::{Alert, AlertVariant};
use boardstudio_web_ui_shared::ui::button::{Button, ButtonVariant};
use dioxus::prelude::*;
use sections::{
    CircuitCopySectionInput, SupportsSectionInput, VikSectionInput, module_ports,
    render_circuit_copy_section, render_constituents_section, render_placement_fields,
    render_supports_section, render_vik_section,
};
use std::collections::BTreeMap;
use types::{
    ConstituentAction, ModuleDraftCtx, RuntimeHandle, SupportDraft, module_resolver,
    mounted_owner_current,
};

pub fn inspector(input: InspectorInput) -> Element {
    let owner_key = format!("{:?}:{}", input.scope, input.module_id);
    rsx! {
        PcbMountedModuleInspector {
            key: "{owner_key}",
            runtime: RuntimeHandle(input.runtime),
            snapshot: input.snapshot,
            scope: input.scope,
            module_id: input.module_id,
            selected_context: input.selected_context,
            on_place_component: input.on_place_component,
        }
    }
}

fn save_mounted_module_placement(
    value: MountedModule,
    snapshot: &AcceptedSnapshot,
    mut changes: Signal<Option<MountedModule>>,
    mut feedback: Signal<String>,
    mut preparing: Signal<bool>,
    submit: impl Fn(&str, EditOperation) -> Result<AcceptedSnapshot, String> + Clone + 'static,
) {
    let automatic_id = format!("{}/vik-host-connector", value.id);
    let connector = value.connection.as_ref().map(|connection| {
        connector_admission(
            &connection.host_connector_part_id,
            &automatic_id,
            host_connector_is_on_board(
                &snapshot.document,
                &value.host_board_id,
                &connection.host_connector_part_id,
            ),
            snapshot
                .document
                .parts
                .iter()
                .any(|part| part.id == connection.host_connector_part_id),
        )
    });
    let needs_connector = matches!(connector, Some(ConnectorAdmission::CreateAutomatic));
    if matches!(connector, Some(ConnectorAdmission::Reject)) {
        feedback.set("Choose a VIK host connector on this board, or clear the connection.".into());
        return;
    }
    let mut finish = move |connector| match submit(
        "mounted-module-placement",
        EditOperation::SetMountedModule {
            instance: Box::new(value.clone()),
            definition: None,
            host_connector_definition: connector,
        },
    ) {
        Ok(_) => {
            let current_draft = changes().unwrap_or_else(|| value.clone());
            if current_draft == value {
                changes.set(None);
            }
            feedback.set(String::new());
        }
        Err(message) => feedback.set(message),
    };
    if needs_connector {
        preparing.set(true);
        spawn(async move {
            let result = load_horizontal_host_connector_definition().await;
            preparing.set(false);
            match result {
                Ok(definition) => finish(Some(Box::new(definition))),
                Err(message) => feedback.set(message),
            }
        });
    } else {
        finish(None);
    }
}

#[component]
fn PcbMountedModuleInspector(
    runtime: RuntimeHandle,
    snapshot: AcceptedSnapshot,
    scope: Scope,
    module_id: String,
    selected_context: Signal<Option<ScopedTreeContext>>,
    on_place_component: EventHandler<ComponentPlacementAction>,
) -> Element {
    let input = InspectorInput {
        runtime: runtime.0,
        snapshot,
        scope,
        module_id,
        selected_context,
        on_place_component,
    };
    let app = boardstudio_web_ui_model::store::use_app_store();
    let _ = app.document.read();
    let document = &input.snapshot.document;
    let Some(instance) = document.modules.iter().find(|module| {
        module.id == input.module_id && module.host_board_id == input.scope.board_id
    }) else {
        return rsx! { p { role: "status", "This mounted module is no longer available on the selected board." } };
    };
    let Some(definition) = document
        .module_definitions
        .iter()
        .find(|definition| definition.id == instance.definition_id)
    else {
        return rsx! { p { role: "status", "The mounted module source definition is missing." } };
    };
    let accepted = use_memo(use_reactive((instance,), |(value,)| value));
    let changes = use_signal(|| None::<MountedModule>);
    let mut feedback = use_signal(String::new);
    let support_draft = use_signal(SupportDraft::default);
    let joins = use_signal(BTreeMap::<String, String>::new);
    let preparing = use_signal(|| false);
    let editable = input.snapshot.document.id == input.scope.document_id
        && input.snapshot.session_epoch == input.scope.session_epoch;
    let ctx = ModuleDraftCtx {
        changes,
        accepted,
        feedback,
        editable,
    };

    let module_name = definition.name.clone();
    let automatic_connector_id = format!("{}/vik-host-connector", instance.id);
    let current_live = {
        let runtime = input.runtime.clone();
        let scope = input.scope.clone();
        let id = input.module_id.clone();
        let selected = input.selected_context;
        let owner = boardstudio_web_ui_model::ScopedOwner::capture(&input.snapshot, scope);
        move || mounted_owner_current(&runtime, selected, &owner, &id)
    };
    let submit = {
        let runtime = input.runtime.clone();
        let scope = input.scope.clone();
        let id = input.module_id.clone();
        let current = current_live.clone();
        move |label: &str, operation: EditOperation| {
            if current().is_none() {
                return Err("The selected module or accepted project changed.".to_owned());
            }
            runtime.commit(label, module_resolver(scope.clone(), id.clone(), operation))
        }
    };
    let save = {
        let current = current_live;
        let submit = submit.clone();
        move |_| {
            if preparing() {
                return;
            }
            let Some(snapshot) = current() else {
                return;
            };
            save_mounted_module_placement(
                ctx.draft(),
                &snapshot,
                changes,
                feedback,
                preparing,
                submit.clone(),
            );
        }
    };
    let remove = {
        let submit = submit.clone();
        let id = input.module_id.clone();
        move |_| {
            let result = submit(
                "remove-mounted-module",
                EditOperation::RemoveMountedModule { id: id.clone() },
            );
            feedback.set(result.err().unwrap_or_default());
        }
    };

    let boards = document.boards.clone();
    let instances = document
        .hardware
        .as_ref()
        .map(|hardware| hardware.instances.clone())
        .unwrap_or_default();
    let board_id = ctx.draft().host_board_id.clone();
    let instance_options = instances
        .iter()
        .filter(|item| item.board_id == board_id)
        .map(|item| (item.id.clone(), item.name.clone()))
        .collect::<Vec<_>>();
    let resolved_supports = input
        .snapshot
        .scene
        .module_scenes
        .iter()
        .find(|module| module.id == input.module_id)
        .map(|module| module.mount_supports.clone())
        .unwrap_or_default();
    let is_case_attachment = ctx.draft().attachment == ModuleAttachment::Case;
    let support_section = if is_case_attachment {
        "Case support rings"
    } else {
        "Board standoffs"
    };
    let support_kind = if is_case_attachment {
        "ring"
    } else {
        "standoff"
    };
    let connectors = document
        .parts
        .iter()
        .filter(|part| {
            document
                .boards
                .iter()
                .find(|board| board.id == board_id)
                .is_some_and(|board| board.part_ids.contains(&part.id))
                && document
                    .definitions
                    .iter()
                    .find(|definition| definition.id == part.definition_id)
                    .and_then(|definition| definition.hardware_profile.as_ref())
                    .is_some_and(|profile| profile.vik_role == Some(VikRole::Host))
        })
        .map(|part| (part.id.clone(), part.reference.clone()))
        .collect::<Vec<_>>();
    let automatic_connector_can_be_created = !document
        .parts
        .iter()
        .any(|part| part.id == automatic_connector_id);
    let default_module_port_id = definition
        .interfaces
        .iter()
        .find(|port| port.role == VikRole::Module)
        .map(|port| port.id.clone())
        .unwrap_or_default();
    let embedded_circuits = document
        .embedded_circuits
        .iter()
        .filter(|circuit| {
            circuit.definition_id == definition.id && circuit.host_board_id == board_id
        })
        .cloned()
        .collect::<Vec<_>>();
    let circuit_nets = definition
        .circuit
        .as_ref()
        .map(|circuit| circuit.ports.keys().cloned().collect::<Vec<_>>())
        .unwrap_or_default();
    let constituent_actions = definition
        .constituents
        .iter()
        .enumerate()
        .map(|(index, constituent)| ConstituentAction {
            index,
            reference: constituent.reference.clone(),
            name: constituent.name.clone(),
            footprint: constituent.footprint.clone(),
            purchased: constituent.purchased,
            module_definition_id: definition.id.clone(),
            source_definition: constituent.definition_id.as_ref().and_then(|id| {
                definition
                    .circuit
                    .as_ref()?
                    .definitions
                    .iter()
                    .find(|source| &source.id == id)
                    .cloned()
            }),
        })
        .collect::<Vec<_>>();
    let host_nets = document
        .boards
        .iter()
        .find(|board| board.id == board_id)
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
            let placement = ctx.draft();
            let result = submit(
                "embed-module-circuit",
                EditOperation::EmbedModuleCircuit {
                    id: format!("circuit/embedded-{}", runtime.operation().0),
                    definition: source.clone(),
                    host_board_id: placement.host_board_id,
                    pose: boardstudio_model::model::Pose2 {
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
        section {
            class: "grid gap-2.5 min-w-0 overflow-auto p-4 text-foreground [&_h2]:m-0 [&_h2]:text-lg [&_p]:m-0 [&_p]:text-xs [&_p]:leading-normal [&_p]:text-muted-foreground",
            "aria-label": "Mounted module placement",
            h2 { "{module_name} placement" }
            p { "Placement edits affect this project instance. Source footprint artwork remains owned by the module." }
            {render_placement_fields(ctx, boards, instances, instance_options)}
            {render_supports_section(
                ctx,
                SupportsSectionInput {
                    support_section,
                    support_kind,
                    source_mounts: definition.mounts.clone(),
                    resolved_supports,
                    support_draft,
                },
            )}
            ToggleField {
                label: "Detached",
                checked: ctx.draft().detached,
                disabled_reason: (!editable).then(|| "Module is read-only".to_owned()),
                on_commit: move |checked| ctx.edit(|value| value.detached = checked)
            }
            {render_vik_section(
                ctx,
                VikSectionInput {
                    connectors,
                    automatic_connector_id,
                    automatic_connector_can_be_created,
                    default_module_port_id,
                    module_ports: module_ports(definition),
                },
            )}
            if definition.circuit.is_some() {
                {render_circuit_copy_section(
                    CircuitCopySectionInput {
                        editable,
                        circuit_nets,
                        host_nets,
                        joins,
                        embedded_circuits,
                        feedback,
                    },
                    embed,
                    submit,
                )}
            }
            {render_constituents_section(
                editable,
                definition.circuit.is_some(),
                constituent_actions,
                input.on_place_component,
            )}
            div { class: "flex flex-wrap gap-2 mt-1",
                Button {
                    class: TOUCH_CLS,
                    disabled: !editable
                        || preparing()
                        || ctx
                            .draft()
                            .connection
                            .as_ref()
                            .is_some_and(|connection| connection.host_connector_part_id.is_empty()),
                    onclick: save,
                    "Save placement"
                }
                Button {
                    variant: ButtonVariant::Destructive,
                    class: TOUCH_CLS,
                    disabled: !editable,
                    onclick: remove,
                    "Remove module"
                }
            }
            if !feedback().is_empty() {
                Alert { variant: AlertVariant::Destructive, "{feedback()}" }
            }
        }
    }
}

// Connector admission runs natively via `crate::connector_admission` tests.
