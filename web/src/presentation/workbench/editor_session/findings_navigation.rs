use super::super::*;

pub(super) fn navigate_scoped_handler(
    runtime: Rc<Runtime>,
    adapter: SelectionAdapter,
    interaction: LayoutInteraction,
    generation: u64,
) -> impl FnMut((Scope, String, Option<String>)) + Clone + 'static {
    let mut selected_context = adapter.selected_context;
    let mut anchor_scope = adapter.anchor_scope;
    move |(captured_scope, board_id, instance_id): (Scope, String, Option<String>)| {
        if runtime.scope().as_ref() != Some(&captured_scope) || (adapter.generation)() != generation
        {
            return;
        }
        let model = runtime.model();
        let valid_board = model.accepted.as_ref().is_some_and(|snapshot| {
            snapshot
                .document
                .boards
                .iter()
                .any(|board| board.id == board_id)
                && instance_id.as_ref().is_none_or(|instance_id| {
                    snapshot.document.hardware.as_ref().is_some_and(|hardware| {
                        hardware.instances.iter().any(|instance| {
                            instance.id == *instance_id && instance.board_id == board_id
                        })
                    })
                })
        });
        if !valid_board {
            return;
        }
        if captured_scope.board_id == board_id && captured_scope.instance_id == instance_id {
            return;
        }
        interaction.cancel_scoped(&captured_scope);
        selected_context.set(None);
        anchor_scope.set(None);
        runtime.submit(Event::Navigate {
            operation_id: runtime.operation(),
            board_id,
            instance_id,
        });
    }
}

pub(super) fn navigate_handler(
    runtime: Rc<Runtime>,
    adapter: SelectionAdapter,
    mut navigate_scoped: impl FnMut((Scope, String, Option<String>)) + Clone + 'static,
    generation: u64,
    instance_selection: InstanceSelection,
) -> impl FnMut((Scope, String, Option<String>)) + Clone + 'static {
    move |(captured_scope, board_id, requested_instance): (Scope, String, Option<String>)| {
        if runtime.scope().as_ref() != Some(&captured_scope) || (adapter.generation)() != generation
        {
            return;
        }
        let model = runtime.model();
        let Some(snapshot) = model.accepted.as_ref() else {
            return;
        };
        if !snapshot
            .document
            .boards
            .iter()
            .any(|board| board.id == board_id)
        {
            return;
        }
        if let Some(id) = requested_instance {
            let valid = snapshot.document.hardware.as_ref().is_some_and(|hardware| {
                hardware
                    .instances
                    .iter()
                    .any(|instance| instance.id == id && instance.board_id == board_id)
            });
            if !valid {
                return;
            }
            instance_selection.reconcile(snapshot.session_epoch, snapshot.document.id.clone(), id);
        }
        let instance_id = instance_selection::resolve(
            &snapshot.document,
            snapshot.session_epoch,
            &board_id,
            instance_selection.0.read().as_ref(),
        )
        .map(str::to_owned);
        navigate_scoped((captured_scope, board_id, instance_id));
    }
}

pub(super) struct PhysicalSetupReconcileInput {
    pub instance_preference: Signal<Option<instance_selection::Preference>>,
    pub physical_setup_busy: Signal<Option<boardstudio_application::OperationId>>,
    pub observed_version: u64,
    pub observed_interaction_version: u64,
    pub runtime: Rc<Runtime>,
    pub adapter: SelectionAdapter,
    pub scope: Scope,
    pub token: boardstudio_application::SnapshotToken,
    pub revision: u64,
    pub generation: u64,
    pub interaction: LayoutInteraction,
}

pub(super) fn use_physical_setup_reconcile(
    input: PhysicalSetupReconcileInput,
    mut navigate_scoped: impl FnMut((Scope, String, Option<String>)) + 'static,
) {
    let PhysicalSetupReconcileInput {
        instance_preference,
        physical_setup_busy,
        observed_version,
        observed_interaction_version,
        runtime,
        adapter,
        scope,
        token,
        revision,
        generation,
        interaction,
    } = input;
    let preference_version = instance_preference();
    let physical_setup_busy_value = physical_setup_busy();
    let durability_version = try_use_context::<boardstudio_web_ui_shared::DurabilityVersion>();
    use_effect(use_reactive(
        (
            &observed_version,
            &preference_version,
            &observed_interaction_version,
            &physical_setup_busy_value,
        ),
        {
            move |_| {
                let _ = durability_version.map(|d| d.0());
                let model = runtime.model();
                if runtime.scope().as_ref() != Some(&scope)
                    || (adapter.generation)() != generation
                    || !instance_selection::can_reconcile(&model)
                    || physical_setup_busy.peek().is_some()
                    || interaction.part_drag().is_some()
                    || interaction.pan().is_some()
                {
                    return;
                }
                let Some(snapshot) = model.accepted.as_ref() else {
                    return;
                };
                if snapshot.token != token || snapshot.document.revision != revision {
                    return;
                }
                let instance_id = instance_selection::resolve(
                    &snapshot.document,
                    snapshot.session_epoch,
                    &scope.board_id,
                    instance_preference.read().as_ref(),
                )
                .map(str::to_owned);
                if instance_id != scope.instance_id {
                    navigate_scoped((scope.clone(), scope.board_id.clone(), instance_id));
                }
            }
        },
    ));
}

pub(super) fn use_selection_cleanup(adapter: SelectionAdapter) {
    let layout_input = use_context::<layout_input::LayoutInput>();
    let cleanup_registration = use_hook({
        let adapter = adapter.clone();
        move || {
            let id = adapter.next_cleanup_id.get();
            adapter.next_cleanup_id.set(id.wrapping_add(1).max(1));
            let cleanup: selection::Cleanup = Rc::new(move || {
                layout_input.dispatch(CanvasEvent::ScopeChanged);
            });
            *adapter.cleanup.borrow_mut() = Some((id, cleanup));
            id
        }
    });
    use_drop({
        let adapter = adapter.clone();
        move || {
            let mut registered = adapter.cleanup.borrow_mut();
            if registered
                .as_ref()
                .is_some_and(|(id, _)| id == &cleanup_registration)
            {
                registered.take();
            }
        }
    });
}

pub(super) type NavigateFn = Box<dyn FnMut((Scope, String, Option<String>))>;

pub(super) fn use_navigation_bundle(
    state: &super::session_state::SessionState,
    physical_setup_mount: &pcb_physical_setup::PhysicalSetupMount,
    cam: &super::camera::CamNamed,
    snapshot: &AcceptedSnapshot,
    render_scope: &Scope,
    workspace_routing: WorkspaceRoutingSlots,
) -> (EventHandler<String>, NavigateFn, bool) {
    let editor = use_context::<boardstudio_web_ui_model::editor::EditorContext>();
    let runtime = &editor.runtime();
    let adapter = &state.adapter;
    let svg = &cam.svg_surface.svg;
    let render_generation = state.render_generation;
    let interaction = use_context::<LayoutInteraction>();
    let instance_preference = editor.instance_selection.0;
    let case_selection = state.case_selection;
    let layout_owner = &state.view.layout_owner;
    let observed_version = state.observed_version;
    let observed_interaction_version = cam.placement.observed_interaction_version;
    let instance_selection = editor.instance_selection;
    let model = &state.view.model;
    let navigate_scoped = navigate_scoped_handler(
        runtime.clone(),
        adapter.clone(),
        interaction,
        render_generation,
    );
    let navigate = navigate_handler(
        runtime.clone(),
        adapter.clone(),
        navigate_scoped.clone(),
        render_generation,
        instance_selection,
    );
    super::super::finding_navigation::use_finding_navigator(
        adapter.clone(),
        layout_owner.clone(),
        workspace_routing,
        case_selection,
        svg.clone(),
        model.active_board_id.clone(),
    );
    use_physical_setup_reconcile(
        PhysicalSetupReconcileInput {
            instance_preference,
            physical_setup_busy: physical_setup_mount.busy,
            observed_version,
            observed_interaction_version,
            runtime: runtime.clone(),
            adapter: adapter.clone(),
            scope: render_scope.clone(),
            token: snapshot.token,
            revision: snapshot.document.revision,
            generation: render_generation,
            interaction,
        },
        navigate_scoped.clone(),
    );
    let instance_scope_pending = !instance_selection.is_current(model);
    let on_show_configured_board =
        crate::presentation::case_workspace::on_show_configured_board_handler(
            navigate.clone(),
            render_scope.clone(),
        );
    use_selection_cleanup(adapter.clone());
    (
        on_show_configured_board,
        Box::new(navigate.clone()),
        instance_scope_pending,
    )
}
