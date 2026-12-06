//! Private editor for the placement of one accepted mounted-module instance.
//! Module source definitions and their footprint/circuit ownership remain untouched.

mod circuit;
mod placement;
mod sections;
mod types;

pub use types::InspectorInput;

use boardstudio_application::{AcceptedSnapshot, Scope};
use boardstudio_model::model::{EditOperation, ModuleAttachment, MountedModule, VikRole};
use boardstudio_web_ui_model::{PtrArc, state::ComponentPlacementAction, tree::ScopedTreeContext};
use boardstudio_web_ui_shared::inspector_fields::{TOUCH_CLS, ToggleField};
use boardstudio_web_ui_shared::ui::alert::{Alert, AlertVariant};
use boardstudio_web_ui_shared::ui::button::{Button, ButtonVariant};
use dioxus::prelude::*;
use placement::save_mounted_module_placement;
use sections::{
    SupportsSectionInput, VikSectionInput, module_ports, render_placement_fields,
    render_supports_section, render_vik_section,
};
use std::collections::BTreeMap;
use types::{ModuleDraftCtx, RuntimeHandle, SupportDraft, module_resolver, mounted_owner_current};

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
    let instance_index = document.modules.iter().position(|module| {
        module.id == input.module_id && module.host_board_id == input.scope.board_id
    });
    let document_key = PtrArc(document.clone());
    let accepted = use_memo(use_reactive(
        (&document_key, &instance_index),
        |(document, index)| index.map(|index| document.modules[index].clone()),
    ));
    let changes = use_signal(|| None::<MountedModule>);
    let mut feedback = use_signal(String::new);
    let support_draft = use_signal(SupportDraft::default);
    let joins = use_signal(BTreeMap::<String, String>::new);
    let preparing = use_signal(|| false);

    let Some(instance) = instance_index.map(|index| &document.modules[index]) else {
        return rsx! { p { role: "status", "This mounted module is no longer available on the selected board." } };
    };
    let Some(definition) = document
        .module_definitions
        .iter()
        .find(|definition| definition.id == instance.definition_id)
    else {
        return rsx! { p { role: "status", "The mounted module source definition is missing." } };
    };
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
            if let Some(draft) = ctx.draft() {
                save_mounted_module_placement(draft, &snapshot, ctx, preparing, submit.clone());
            }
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

    let draft = ctx.draft().unwrap_or_else(|| instance.clone());
    let board_id = &draft.host_board_id;
    let resolved_supports = input
        .snapshot
        .scene
        .module_scenes
        .iter()
        .find(|module| module.id == input.module_id)
        .map(|module| module.mount_supports.clone())
        .unwrap_or_default();
    let is_case_attachment = draft.attachment == ModuleAttachment::Case;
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
    let host_board = document.boards.iter().find(|board| &board.id == board_id);
    let connectors = document
        .parts
        .iter()
        .filter(|part| {
            host_board.is_some_and(|board| board.part_ids.contains(&part.id))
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
    rsx! {
        section {
            class: "grid gap-2.5 min-w-0 overflow-auto p-4 text-foreground [&_h2]:m-0 [&_h2]:text-lg [&_p]:m-0 [&_p]:text-xs [&_p]:leading-normal [&_p]:text-muted-foreground",
            "aria-label": "Mounted module placement",
            h2 { "{module_name} placement" }
            p { "Placement edits affect this project instance. Source footprint artwork remains owned by the module." }
            {render_placement_fields(ctx, &draft, document)}
            {render_supports_section(
                ctx,
                &draft,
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
                checked: draft.detached,
                disabled_reason: (!editable).then(|| "Module is read-only".to_owned()),
                on_commit: move |checked| ctx.edit(|value| value.detached = checked)
            }
            {render_vik_section(
                ctx,
                &draft,
                VikSectionInput {
                    connectors,
                    automatic_connector_id,
                    automatic_connector_can_be_created,
                    default_module_port_id,
                    module_ports: module_ports(definition),
                },
            )}
            {circuit::render(&input, definition, board_id, host_board, ctx, joins, submit)}
            div { class: "flex flex-wrap gap-2 mt-1",
                Button {
                    class: TOUCH_CLS,
                    disabled: !editable
                        || preparing()
                        || draft.connection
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
