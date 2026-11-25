//! Parts-owned Objects, canvas placeholder and Inspector composition.
use super::parts::{
    PartsInspectorPanel, PartsLibraryPanel, PartsPreviewWorkspace, PartsQuery, PartsSelection,
};
use super::*;
use boardstudio_application::Scope;
use boardstudio_web_ui_model::Workspace;
use boardstudio_web_ui_shared::ui::button::{Button, ButtonVariant};
use dioxus::prelude::*;

#[derive(Clone, Copy)]
pub(super) struct PartsWorkspaceState {
    query: PartsQuery,
    selected: PartsSelection,
    assembly_selection: Signal<Option<super::parts::MatrixPresetId>>,
    assembly_orientation: Signal<super::parts::SwitchOrientation>,
    selection_generation: Signal<u64>,
    preview_activation: Signal<u64>,
    generator_draft: Signal<Option<super::parts::GeneratorPreviewDraft>>,
}

pub(super) fn use_parts_workspace_state() -> PartsWorkspaceState {
    let state = PartsWorkspaceState {
        query: use_signal(String::new),
        selected: use_signal(|| None),
        assembly_selection: use_signal(|| None),
        assembly_orientation: use_signal(|| super::parts::SwitchOrientation::South),
        selection_generation: use_signal(|| 0),
        preview_activation: use_signal(|| 0),
        generator_draft: use_signal(|| None),
    };
    use_context_provider(|| super::parts::PartsAssemblySelection(state.assembly_selection));
    use_context_provider(|| super::parts::PartsAssemblyOrientation(state.assembly_orientation));
    use_context_provider(|| super::parts::PartsSelectionGeneration(state.selection_generation));
    use_context_provider(|| super::parts::PartsPreviewActivation(state.preview_activation));
    use_context_provider(|| super::parts::GeneratorDraftStore(state.generator_draft));
    state
}

impl PartsWorkspaceState {
    pub(super) fn query(self) -> PartsQuery {
        self.query
    }
    pub(super) fn selected(self) -> PartsSelection {
        self.selected
    }
    pub(super) fn assembly_orientation(self) -> Signal<super::parts::SwitchOrientation> {
        self.assembly_orientation
    }
    pub(super) fn selection_generation(self) -> Signal<u64> {
        self.selection_generation
    }
    pub(super) fn select_mounted_module(mut self, scope: Scope, definition_id: &str) {
        self.selected
            .set(Some((Some(scope), format!("module:{definition_id}"))));
        self.selection_generation
            .with_mut(|g| *g = g.wrapping_add(1));
        self.preview_activation.with_mut(|a| *a = a.wrapping_add(1));
    }
}

pub(super) struct PartsRouteInput {
    pub(crate) matrix_placement_busy: bool,
    pub(crate) on_place_assembly: EventHandler<super::objects::MatrixPlacementSource>,
    pub(crate) on_open_module_placement: EventHandler<String>,
    pub(crate) on_module_attached: EventHandler<super::parts::AttachedModuleNavigation>,
}

#[component]
pub(super) fn PartsWorkspace(route: super::workspace_composition::PartsRoute) -> Element {
    use super::workspace_composition::{SessionViewHandle, session_view};
    use boardstudio_web_ui_model::use_app_store;

    let store = use_app_store();
    match session_view(store) {
        Some(view) => rsx! {
            PartsWorkspaceBody { route, view: SessionViewHandle::new(view) }
        },
        None => rsx! {},
    }
}

#[component]
fn PartsWorkspaceBody(
    route: super::workspace_composition::PartsRoute,
    view: super::workspace_composition::SessionViewHandle,
) -> Element {
    use super::workspace_composition::{
        WorkspaceSurfaces, use_publish_surfaces, use_session_mounts,
    };
    use boardstudio_web_ui_model::use_app_store;

    let view = view.0;
    let store = use_app_store();
    let mounts = use_session_mounts();
    let parts = &route.0;
    let adapter = use_context::<SelectionAdapter>();
    let state = use_context::<PartsWorkspaceState>();
    let layout = use_context::<super::layout_workspace::LayoutWorkspaceState>();
    let placement = &mounts.part_placement;
    let scope = view.owner.scope.clone();
    let snapshot = &view.snapshot;
    let objects = rsx! {
        PartsLibraryPanel {
            snapshot: snapshot.clone(),
            scope: scope.clone(),
            workspace: store.workspace,
            query: state.query(),
            selected: state.selected(),
            on_select: move |_| {
                let mut panels = store.panels;
                panels.objects_open.set(false);
                panels.inspector_open.set(true);
            },
        }
    };
    let inspector = rsx! {
        PartsInspectorPanel {
            snapshot: snapshot.clone(),
            scope: scope.clone(),
            query: state.query(),
            selected: state.selected(),
            selected_context: adapter.selected_context,
            on_place_controller: placement.on_place_controller,
            on_place_component: placement.on_place_component,
            controller_placement_enabled: placement.controller_placement_enabled,
            placement_busy: placement.busy || parts.matrix_placement_busy,
            placement_error: mounts.placement_error(),
            layout_target: mounts.layout_target,
            on_place_assembly: parts.on_place_assembly,
            on_board_placed: move |_| layout.selection_kind().set(super::objects::LayoutSelectionKind::Part),
            on_open_module_placement: parts.on_open_module_placement,
            on_module_attached: parts.on_module_attached,
        }
    };
    let canvas = rsx! {
        if let Some(on_back) = placement.controller_back {
            Button { variant: ButtonVariant::Secondary, onclick: move |_| on_back.call(()), "Back to PCB" }
        }
        PartsPreviewWorkspace { snapshot: snapshot.clone(), scope, query: state.query(), selected: state.selected() }
    };
    use_publish_surfaces(
        Workspace::Parts,
        WorkspaceSurfaces {
            objects,
            inspector,
            canvas,
            toolbar: rsx! {},
            status: rsx! {},
            layers: rsx! {},
        },
    );
    rsx! {}
}

pub(in crate::presentation) struct OnOpenModulePlacementInput {
    pub runtime: Rc<Runtime>,
    pub adapter: SelectionAdapter,
    pub scope: Scope,
    pub token: boardstudio_application::SnapshotToken,
    pub revision: u64,
    pub workspace: Signal<Workspace>,
    pub objects_open: Signal<bool>,
    pub inspect_open: Signal<bool>,
    pub instance_selection: InstanceSelection,
    pub parts_selection: parts::PartsSelection,
}

/// Verify whether a mounted module may be admitted into the PCB workspace.
pub(in crate::presentation) fn can_admit_mounted_module_to_pcb(
    instance_selection: &InstanceSelection,
    model: &ReadModel,
    scope: &Scope,
    module_id: &str,
    definition_id: &str,
    token: boardstudio_application::SnapshotToken,
    revision: u64,
) -> bool {
    if !active_board_scope_matches(model, scope) || !instance_selection.is_current(model) {
        return false;
    }
    let Some(accepted) = model
        .accepted
        .as_ref()
        .filter(|snapshot| snapshot.token == token && snapshot.document.revision == revision)
    else {
        return false;
    };
    accepted.document.modules.iter().any(|module| {
        module.id == module_id
            && module.definition_id == definition_id
            && module.host_board_id == scope.board_id
    })
}

fn open_pcb_inspector(
    mut workspace: Signal<Workspace>,
    mut objects_open: Signal<bool>,
    mut inspect_open: Signal<bool>,
) {
    workspace.set(Workspace::Pcb);
    objects_open.set(false);
    inspect_open.set(true);
}

pub(in crate::presentation) fn on_open_module_placement_handler(
    input: OnOpenModulePlacementInput,
) -> EventHandler<String> {
    let OnOpenModulePlacementInput {
        runtime,
        adapter,
        scope,
        token,
        revision,
        workspace,
        objects_open,
        inspect_open,
        instance_selection,
        parts_selection,
    } = input;
    use_callback(move |module_id: String| {
        if workspace() != Workspace::Parts || runtime.scope().as_ref() != Some(&scope) {
            return;
        }
        let model = runtime.model();
        let current_context = adapter.selected_context.read().clone();
        let Some(current_context) = current_context.filter(|selected| {
            selected.scope == scope
                && matches!(
                    &selected.context,
                    objects::TreeContext::MountedModule { board_id, module_id: selected_id }
                        if board_id == &scope.board_id && selected_id == &module_id
                )
        }) else {
            return;
        };
        if !selection::context_is_current(&model, &scope, &current_context.context) {
            return;
        }
        let Some(definition_id) = parts_selection().and_then(|(selected_scope, id)| {
            (selected_scope == Some(scope.clone()))
                .then(|| id.strip_prefix("module:").map(str::to_owned))
                .flatten()
        }) else {
            return;
        };
        if can_admit_mounted_module_to_pcb(
            &instance_selection,
            &model,
            &scope,
            &module_id,
            &definition_id,
            token,
            revision,
        ) {
            open_pcb_inspector(workspace, objects_open, inspect_open);
        }
    })
}

pub(in crate::presentation) struct OnModuleAttachedInput {
    pub runtime: Rc<Runtime>,
    pub adapter: SelectionAdapter,
    pub workspace: Signal<Workspace>,
    pub objects_open: Signal<bool>,
    pub inspect_open: Signal<bool>,
    pub parts_selection_generation: Signal<u64>,
    pub parts_selection: parts::PartsSelection,
    pub instance_selection: InstanceSelection,
}

pub(in crate::presentation) fn on_module_attached_handler(
    input: OnModuleAttachedInput,
) -> EventHandler<parts::AttachedModuleNavigation> {
    let OnModuleAttachedInput {
        runtime,
        mut adapter,
        workspace,
        objects_open,
        inspect_open,
        parts_selection_generation,
        parts_selection,
        instance_selection,
    } = input;
    use_callback(move |request: parts::AttachedModuleNavigation| {
        if workspace() != Workspace::Parts
            || runtime.scope().as_ref() != Some(&request.scope)
            || parts_selection_generation() != request.selection_generation
            || parts_selection()
                != Some((
                    Some(request.scope.clone()),
                    format!("module:{}", request.definition_id),
                ))
        {
            return;
        }
        let model = runtime.model();
        let context = objects::TreeContext::MountedModule {
            board_id: request.scope.board_id.clone(),
            module_id: request.module_id.clone(),
        };
        if !selection::context_is_current(&model, &request.scope, &context)
            || !can_admit_mounted_module_to_pcb(
                &instance_selection,
                &model,
                &request.scope,
                &request.module_id,
                &request.definition_id,
                request.snapshot_token,
                request.revision,
            )
        {
            return;
        }
        adapter
            .selected_context
            .set(Some(objects::ScopedTreeContext {
                scope: request.scope.clone(),
                context,
            }));
        adapter.anchor_scope.set(None);
        let _ = runtime.select_parts(Vec::new(), Vec::new(), SelectionMode::Replace);
        open_pcb_inspector(workspace, objects_open, inspect_open);
    })
}
