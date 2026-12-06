//! Parts-owned saved assembly list and the first authoring slice of F4.6.
use crate::parts_custom_definition::replacement_commit;
use boardstudio_application::{
    AcceptedSnapshot, Durability, EditResolver, Lifecycle, Resolution, Scope,
};
use boardstudio_model::model::{
    AssemblyDefinition, AssemblyMember, Asset, EditOperation, Part, PartDefinition, PartModel,
    Pose2, ProjectDoc, Side, Vec2,
};
use boardstudio_web_catalogue::catalogue::CatalogEntry;
use boardstudio_web_ui_model::{ScopedOwner, Workspace};
use boardstudio_web_ui_shared::dom;
use boardstudio_web_ui_shared::inspector_fields::{
    NumericField, SelectField, TOUCH_CLS, TextCommitField,
};
use boardstudio_web_ui_shared::ui::{
    alert::{Alert, AlertVariant},
    button::{Button, ButtonVariant},
    callout::{Callout, CalloutVariant},
    item::{Item, ItemGroup, ItemSize},
};
use dioxus::prelude::*;
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
struct AssemblyDraft {
    base: Option<AssemblyDefinition>,
    value: AssemblyDefinition,
    assets: Vec<Asset>,
    document_id: String,
    session_epoch: boardstudio_application::SessionEpoch,
    scope: Option<Scope>,
}

impl AssemblyDraft {
    fn open(
        base: Option<AssemblyDefinition>,
        value: AssemblyDefinition,
        snapshot: &AcceptedSnapshot,
        scope: Option<Scope>,
    ) -> Self {
        Self {
            base,
            value,
            assets: Vec::new(),
            document_id: snapshot.document.id.clone(),
            session_epoch: snapshot.session_epoch,
            scope,
        }
    }
}

/// Saved reusable assemblies are project data; editor fields stay local until one
/// accepted document edit commits them through the existing Session path.
#[component]
pub fn SavedAssembliesEditor(
    snapshot: AcceptedSnapshot,
    scope: Option<Scope>,
    catalogue_entries: Option<Rc<Vec<CatalogEntry>>>,
    selected_context: Signal<Option<super::super::objects::ScopedTreeContext>>,
    on_place: EventHandler<super::super::objects::MatrixPlacementSource>,
    on_board_placed: EventHandler<()>,
) -> Element {
    let runtime = use_context::<Rc<crate::runtime::Runtime>>();
    let workspace = use_context::<super::super::WorkspaceState>().0;
    if let Some(app) = boardstudio_web_ui_model::store::try_use_app_store() {
        let _ = app.document.read();
    }
    let assembly_selection = use_context::<super::PartsAssemblySelection>().0;
    let assembly_orientation = use_context::<super::PartsAssemblyOrientation>().0;
    let has_preset_definitions = catalogue_entries
        .as_ref()
        .is_some_and(|entries| !entries.is_empty());
    let collect_definitions = {
        let document = snapshot.document.clone();
        let catalogue_entries = catalogue_entries.clone();
        move || -> Vec<PartDefinition> {
            document
                .definitions
                .iter()
                .cloned()
                .chain(catalogue_definitions(&catalogue_entries))
                .collect()
        }
    };
    let state = EditorState {
        editing: use_signal(|| None::<AssemblyDraft>),
        generation: use_signal(|| 0_u64),
        feedback: use_signal(|| None::<String>),
    };
    let EditorState {
        editing,
        generation: editor_generation,
        feedback,
    } = state;
    let preparing_apply = use_signal(|| false);
    let preparing_place = use_signal(|| false);

    let create_action = use_callback({
        let snapshot = snapshot.clone();
        let scope = scope.clone();
        move |_| state.open(new_draft(&snapshot, &scope))
    });
    let action_slot = try_consume_context::<super::AssemblyCreateAction>();
    let action_owner = dioxus::dioxus_core::current_scope_id();
    use_effect(use_reactive((&create_action,), move |(action,)| {
        if let Some(super::AssemblyCreateAction(mut slot)) = action_slot {
            slot.set(Some((action_owner, action)));
        }
    }));
    use_drop(move || {
        if let Some(super::AssemblyCreateAction(mut slot)) = action_slot {
            let owned = slot
                .peek()
                .as_ref()
                .is_some_and(|(owner, _)| *owner == action_owner);
            if owned {
                slot.set(None);
            }
        }
    });
    let customize_preset = {
        let runtime = runtime.clone();
        let scope = scope.clone();
        let catalogue_entries = catalogue_entries.clone();
        move |_| {
            if workspace() != Workspace::Parts {
                return;
            }
            state.open(customized_preset_draft(
                &runtime,
                &scope,
                assembly_selection.peek().as_ref().copied(),
                assembly_orientation.peek().to_owned(),
                &catalogue_entries,
            ));
        }
    };

    let apply_to_matrix = use_callback({
        let runtime = runtime.clone();
        let scope = scope.clone();
        let snapshot = snapshot.clone();
        let collect_definitions = collect_definitions.clone();
        move |assembly| {
            begin_apply_assembly_to_matrix(ApplyAssemblyRequest {
                runtime: runtime.clone(),
                workspace,
                scope: scope.clone(),
                source: snapshot.clone(),
                selected_context,
                catalogue_definitions: collect_definitions(),
                assembly,
                preparing: preparing_apply,
                editor_generation,
                feedback,
            });
        }
    });

    let place_on_board = use_callback({
        let runtime = runtime.clone();
        let scope = scope.clone();
        let snapshot = snapshot.clone();
        let collect_definitions = collect_definitions.clone();
        move |(draft, origin_x, origin_y): (AssemblyDraft, f64, f64)| {
            begin_place_assembly_on_board(PlaceAssemblyRequest {
                runtime: runtime.clone(),
                workspace,
                scope: scope.clone(),
                source: snapshot.clone(),
                definitions: collect_definitions(),
                draft,
                origin_x,
                origin_y,
                preparing: preparing_place,
                selected_context,
                editing,
                on_board_placed,
                editor_generation,
                feedback,
            });
        }
    });

    let save = {
        let runtime = runtime.clone();
        let scope = scope.clone();
        let collect_definitions = collect_definitions.clone();
        move |_| {
            if workspace() != Workspace::Parts {
                return;
            }
            state.save(&runtime, &scope, &collect_definitions);
        }
    };

    let saved_assemblies = snapshot.document.assemblies.clone();
    let draft = editing.read().clone();
    let draft_key = draft
        .as_ref()
        .map(|draft| draft.value.id.clone())
        .unwrap_or_default();
    let has_content = !saved_assemblies.is_empty()
        || draft.is_some()
        || feedback.read().is_some()
        || assembly_selection().is_some()
        || action_slot.is_none();
    if !has_content {
        return rsx! {};
    }
    rsx! {
        boardstudio_web_ui_shared::inspector_primitives::PanelSection {
            title: "Saved assemblies".to_owned(),
            badge: (!saved_assemblies.is_empty()).then(|| saved_assemblies.len().to_string()),
            if action_slot.is_none() {
                Button { variant: ButtonVariant::Secondary, class: "justify-self-start {TOUCH_CLS}", onclick: move |event| create_action.call(event), "+ New assembly" }
            }
            if assembly_selection().is_some() {
                Button {
                    variant: ButtonVariant::Secondary,
                    class: "justify-self-start {TOUCH_CLS}",
                    disabled: !has_preset_definitions,
                    onclick: customize_preset,
                    "Customize 3D assembly"
                }
            }
            if !saved_assemblies.is_empty() {
                {saved_assembly_list(saved_assemblies, state, &snapshot, &scope)}
            }
            if let Some(message) = feedback.read().as_ref() {
                div { role: "status", Callout { variant: CalloutVariant::Info, "{message}" } }
            }
            if let Some(draft) = draft {
                AssemblyDraftFields {
                    key: "{draft_key}",
                    snapshot: snapshot.clone(),
                    draft,
                    definitions: collect_definitions(),
                    place_pending: preparing_place(),
                    matrix_pending: preparing_apply(),
                    selected_context,
                    on_place,
                    on_place_board: place_on_board,
                    on_apply: apply_to_matrix,
                    on_change: move |updated: AssemblyDraft| {
                        let EditorState { mut editing, mut feedback, .. } = state;
                        editing.set(Some(updated));
                        feedback.set(None);
                    },
                    on_save: save,
                    on_close: move |_| state.close(),
                }
            }
        }
    }
}

mod actions;
mod fields;
mod list;
mod placement;
mod recipes;
mod resolvers;
use actions::{
    EditorState, catalogue_definitions, customized_preset_draft, duplicate_draft, new_draft,
};
use fields::AssemblyDraftFields;
use list::saved_assembly_list;
use placement::{
    ApplyAssemblyRequest, PlaceAssemblyRequest, begin_apply_assembly_to_matrix,
    begin_place_assembly_on_board,
};
use recipes::validate_members;
pub use recipes::{
    MatrixPresetId, PRESETS, Preset, SwitchOrientation, customization_recipe, matrix_with_assembly,
    name, preset_info, resolve,
};
use resolvers::{assembly_matrix_resolver, assembly_place_resolver, assembly_save_resolver};

fn next_id(document: &ProjectDoc) -> Result<String, String> {
    let base = crate::runtime::new_project_id()
        .unwrap_or_else(|_| format!("{:x}", dom::now_ms().max(0.0) as u64));
    crate::parts_custom_definition::unique_suffixed_id_capped(&format!("assembly-{base}"), |id| {
        document.assemblies.iter().any(|assembly| assembly.id == id)
    })
    .ok_or_else(|| "Could not allocate a unique assembly identity.".into())
}
