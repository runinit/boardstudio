//! Setup Guide session state, wiring auto-materialization, and `ChromeGuideSlots` composition.
use super::guide_ui::{
    ProjectSetupGuide, ProjectSetupGuideProps, SetupHardwarePreview, activate_stage,
    focus_settings, read_preferences, reveal_panels, write_preferences,
};
use super::project_name::use_setup_project_name;
use crate::runtime::Runtime;
use boardstudio_application::{SelectionMode, SessionEpoch};
use boardstudio_web_ui_model::{
    AppStore, Workspace,
    selection::SelectionAdapter,
    setup_guide::{
        GuideReveal, SetupGuidePreferences, SetupGuidePreferencesSignal, SetupGuideStage,
        SetupWiringError,
    },
    state::{CompactPanelState, SetupGuideRequest, WorkspaceState},
    use_app_store,
};
use boardstudio_web_ui_shared::{
    dom,
    pcb_wiring::SharedPcbWiring,
    ui::{
        button::{Button, ButtonVariant},
        field::FieldError,
    },
    workspace_chrome::ChromeGuideSlots,
};
use dioxus::prelude::*;
use std::{cell::RefCell, collections::BTreeSet, rc::Rc};

mod wiring;
use wiring::{guide_stage_readiness, use_guide_wiring};

/// Filter persisted Setup Guide preferences against the active project, workspace,
/// and transient overlay flags. Pure helper compiled natively for unit tests.
pub fn active_guide_preferences(
    preferences: Option<SetupGuidePreferences>,
    project_id: &str,
    active_workspace: Workspace,
    hide_for_layout_overlay: bool,
    hide_for_controller_picker: bool,
) -> Option<SetupGuidePreferences> {
    preferences.filter(|prefs| {
        prefs.project_id == project_id
            && prefs.open
            && !(active_workspace == Workspace::Layout && hide_for_layout_overlay)
            && !hide_for_controller_picker
    })
}

#[derive(Clone)]
pub struct SetupGuideChromeInput {
    pub created_request: Signal<Option<SetupGuideRequest>>,
    pub requested_workspace_panel: Signal<Option<Workspace>>,
    pub hide_for_layout_overlay: bool,
    pub hide_for_controller_picker: bool,
    pub matrix_count: usize,
    pub can_open_matrix_setup: bool,
    pub placing_matrix: bool,
    pub on_open_matrix_setup: EventHandler<()>,
    pub project_controls: Option<Element>,
    pub matrix_setup: Option<Element>,
    pub case_basics: Option<Element>,
    pub full_case_settings_panel: Option<Element>,
    pub controller_picker: Option<Element>,
    pub on_choose_controller: Option<EventHandler<()>>,
    pub hardware_split: bool,
    pub hardware_wired: bool,
}

pub fn use_setup_guide_chrome(input: SetupGuideChromeInput) -> ChromeGuideSlots {
    let store = use_app_store();
    let runtime = store.runtime();
    let adapter = use_context::<SelectionAdapter>();
    let shared_wiring = try_use_context::<SharedPcbWiring>();
    let guide_preferences = use_guide_preferences();
    let created = (input.created_request)();
    let _ = store.snapshot_meta.read();
    let _ = store.document.read();
    let _ = store.scene.read();
    let snapshot = store.accepted_snapshot();
    let resolved_document = store
        .resolved_document
        .read()
        .as_ref()
        .map(|doc| doc.0.clone());
    let model = runtime.model();
    let workspace = use_context::<WorkspaceState>().0;
    let active_workspace = workspace();
    let project = snapshot.as_ref().map(|snap| {
        let doc = resolved_document.as_deref().unwrap_or(&snap.document);
        (doc.id.as_str(), snap.session_epoch, doc.name.as_str())
    });
    let (project_id, session_epoch, document_name) = project.unwrap_or(("", SessionEpoch(0), ""));
    use_consume_setup_request(
        input.created_request,
        created,
        project_id,
        guide_preferences,
        workspace,
        store.panels,
    );
    let name_edit = use_setup_project_name(runtime.clone());
    let fallback_wiring_error = use_signal(|| None::<String>);
    let wiring_error = try_use_context::<SetupWiringError>()
        .map(|slot| slot.0)
        .unwrap_or(fallback_wiring_error);
    let case_return_stage = use_signal(|| None::<SetupGuideStage>);
    let resolution = use_guide_wiring(
        &runtime,
        shared_wiring.as_ref(),
        guide_preferences,
        wiring_error,
    );
    use_auto_open_matrix(&input, project_id, guide_preferences, active_workspace);

    let guide = (!project_id.is_empty())
        .then(|| {
            active_guide_preferences(
                guide_preferences(),
                project_id,
                active_workspace,
                input.hide_for_layout_overlay,
                input.hide_for_controller_picker,
            )
        })
        .flatten();
    let actions = use_guide_actions(
        input.requested_workspace_panel,
        project_id,
        store,
        adapter,
        workspace,
        guide_preferences,
        case_return_stage,
    );
    let Some(preferences) = guide else {
        return ChromeGuideSlots::default();
    };

    let stage = preferences.current_stage;
    let stage_readiness = guide_stage_readiness(
        snapshot.as_ref(),
        resolved_document.as_deref(),
        &model.active_board_id,
        &resolution,
    );
    let project_name = name_edit.name_value(session_epoch, project_id, document_name);
    let guide_error = name_edit
        .failure_message(session_epoch, project_id)
        .or(wiring_error());
    let show_full_case = case_return_stage().is_some() && active_workspace == Workspace::Case;
    render_guide_slots(
        ProjectSetupGuideProps {
            stage,
            stage_readiness,
            project_name,
            on_name_change: name_edit.on_change,
            on_name_commit: name_edit.on_commit,
            on_stage_change: actions.on_stage_change,
            on_open_workspace: actions.on_open_workspace,
            on_open_matrix_setup: input
                .can_open_matrix_setup
                .then_some(input.on_open_matrix_setup),
            matrix_setup: input.matrix_setup,
            case_basics: input.case_basics,
            controller_picker: input
                .controller_picker
                .filter(|_| stage == SetupGuideStage::Wiring),
            has_matrix: input.matrix_count > 0,
            on_choose_controller: input.on_choose_controller,
            on_dismiss: actions.on_dismiss,
            on_finish: actions.on_finish,
            project_controls: input
                .project_controls
                .filter(|_| stage == SetupGuideStage::Project),
        },
        guide_error,
        show_full_case.then_some(actions.on_back_to_guide),
        input.full_case_settings_panel,
        input.hardware_split,
        input.hardware_wired,
    )
}

fn use_guide_preferences() -> Signal<Option<SetupGuidePreferences>> {
    let fallback = use_signal(|| None);
    let preferences =
        try_use_context::<SetupGuidePreferencesSignal>().map_or(fallback, |sig| sig.0);
    use_context_provider(|| SetupGuidePreferencesSignal(preferences));
    preferences
}

fn persist_preferences(
    mut signal: Signal<Option<SetupGuidePreferences>>,
    preferences: SetupGuidePreferences,
) {
    write_preferences(&preferences);
    signal.set(Some(preferences));
}

fn use_consume_setup_request(
    mut requests: Signal<Option<SetupGuideRequest>>,
    created: Option<SetupGuideRequest>,
    project_id: &str,
    preferences: Signal<Option<SetupGuidePreferences>>,
    mut workspace: Signal<Workspace>,
    panels: CompactPanelState,
) {
    let consumed = use_hook(|| Rc::new(RefCell::new(BTreeSet::<String>::new())));
    let effect_project_id = (!project_id.is_empty()).then(|| project_id.to_owned());
    use_effect(use_reactive!(|effect_project_id, created| {
        let Some(pid) = effect_project_id.as_ref() else {
            return;
        };
        if let Some(req) = created.as_ref().filter(|r| r.project_id == *pid) {
            if !consumed.borrow_mut().insert(req.request_id.clone()) {
                return;
            }
            let stage = if req.start_at_project {
                SetupGuideStage::Project
            } else {
                preferences()
                    .filter(|p| p.project_id == *pid)
                    .map(|p| p.current_stage)
                    .unwrap_or_else(|| read_preferences(pid).current_stage)
            };
            let prefs = SetupGuidePreferences {
                project_id: pid.clone(),
                open: true,
                current_stage: stage,
            };
            persist_preferences(preferences, prefs);
            if req.start_at_project {
                workspace.set(Workspace::Layout);
            } else if stage == SetupGuideStage::Case {
                workspace.set(Workspace::Case);
            }
            reveal_panels(GuideReveal::Guide, panels);
            requests.set(None);
        } else if preferences().as_ref().is_none_or(|p| p.project_id != *pid) {
            let prefs = read_preferences(pid);
            if prefs.open {
                if prefs.current_stage == SetupGuideStage::Case {
                    workspace.set(Workspace::Case);
                }
                reveal_panels(GuideReveal::Guide, panels);
            }
            persist_preferences(preferences, prefs);
        }
    }));
}

fn use_auto_open_matrix(
    input: &SetupGuideChromeInput,
    project_id: &str,
    preferences: Signal<Option<SetupGuidePreferences>>,
    active_workspace: Workspace,
) {
    let auto_open_project_id = project_id.to_owned();
    let on_open_matrix = input.on_open_matrix_setup;
    use_effect(use_reactive(
        (
            &preferences(),
            &active_workspace,
            &input.can_open_matrix_setup,
            &input.matrix_count,
            &input.placing_matrix,
        ),
        move |(preferences, current_workspace, can_open, matrix_count, placing)| {
            if current_workspace == Workspace::Layout
                && can_open
                && matrix_count == 0
                && !placing
                && !auto_open_project_id.is_empty()
                && preferences.as_ref().is_some_and(|preferences| {
                    preferences.project_id == auto_open_project_id
                        && preferences.open
                        && preferences.current_stage == SetupGuideStage::Layout
                })
            {
                on_open_matrix.call(());
            }
        },
    ));
}

struct GuideActions {
    on_stage_change: EventHandler<SetupGuideStage>,
    on_open_workspace: EventHandler<Workspace>,
    on_back_to_guide: EventHandler<()>,
    on_dismiss: EventHandler<()>,
    on_finish: EventHandler<()>,
}

fn use_guide_actions(
    requested_workspace_panel: Signal<Option<Workspace>>,
    project_id: &str,
    store: AppStore,
    adapter: SelectionAdapter,
    workspace: Signal<Workspace>,
    preferences: Signal<Option<SetupGuidePreferences>>,
    mut case_return_stage: Signal<Option<SetupGuideStage>>,
) -> GuideActions {
    let runtime = store.runtime();
    let panels = store.panels;
    let current_preferences = move |project_id: &str| {
        preferences
            .peek()
            .as_ref()
            .filter(|p| !project_id.is_empty() && p.project_id == project_id)
            .cloned()
    };
    let on_stage_change = {
        let project_id = project_id.to_owned();
        let adapter = adapter.clone();
        let runtime = runtime.clone();
        use_callback(move |stage: SetupGuideStage| {
            let Some(mut prefs) = current_preferences(&project_id) else {
                return;
            };
            prefs.current_stage = stage;
            prefs.open = true;
            persist_preferences(preferences, prefs);
            if stage != SetupGuideStage::Case {
                case_return_stage.set(None);
            }
            activate_stage(stage, workspace, requested_workspace_panel, panels);
            clear_selection(&runtime, &adapter);
        })
    };
    let on_open_workspace = {
        let project_id = project_id.to_owned();
        let mut workspace = workspace;
        use_callback(move |target: Workspace| {
            if target == Workspace::Case {
                let return_stage = current_preferences(&project_id)
                    .map_or(SetupGuideStage::Case, |prefs| prefs.current_stage);
                case_return_stage.set(Some(return_stage));
                workspace.set(Workspace::Case);
                return;
            }
            workspace.set(target);
            reveal_panels(GuideReveal::Settings, panels);
            let focus_runtime = runtime.clone();
            let focus_project_id = project_id.clone();
            spawn(async move {
                boardstudio_web_runtime::platform::sleep(0).await;
                if *workspace.peek() == target
                    && focus_runtime
                        .model()
                        .accepted
                        .as_ref()
                        .is_some_and(|snapshot| snapshot.document.id == focus_project_id)
                {
                    focus_settings(target);
                }
            });
            clear_selection(&runtime, &adapter);
        })
    };
    let on_back_to_guide = {
        let project_id = project_id.to_owned();
        use_callback(move |()| {
            let return_stage = (*case_return_stage.peek()).unwrap_or(SetupGuideStage::Case);
            case_return_stage.set(None);
            if let Some(mut prefs) = current_preferences(&project_id) {
                prefs.current_stage = return_stage;
                prefs.open = true;
                persist_preferences(preferences, prefs);
            }
            activate_stage(return_stage, workspace, requested_workspace_panel, panels);
        })
    };
    let dismiss_guide = move |project_id: &str| {
        let mut return_stage = case_return_stage;
        return_stage.set(None);
        if let Some(mut prefs) = current_preferences(project_id) {
            prefs.open = false;
            persist_preferences(preferences, prefs);
        }
    };
    let on_dismiss = {
        let project_id = project_id.to_owned();
        use_callback(move |()| {
            if let Some(main) = dom::get_element_by_id("m1-workbench") {
                dom::focus_prevent_scroll(&main);
            }
            dismiss_guide(&project_id);
        })
    };
    let on_finish = {
        let project_id = project_id.to_owned();
        let mut workspace = workspace;
        use_callback(move |()| {
            workspace.set(Workspace::Layout);
            dismiss_guide(&project_id);
        })
    };
    GuideActions {
        on_stage_change,
        on_open_workspace,
        on_back_to_guide,
        on_dismiss,
        on_finish,
    }
}

fn clear_selection(runtime: &Rc<Runtime>, adapter: &SelectionAdapter) {
    let mut selected_context = adapter.selected_context;
    let mut anchor_scope = adapter.anchor_scope;
    selected_context.set(None);
    anchor_scope.set(None);
    let _ = runtime.select_parts(Vec::new(), Vec::new(), SelectionMode::Replace);
}

fn render_guide_slots(
    guide: ProjectSetupGuideProps,
    guide_error: Option<String>,
    on_back_to_guide: Option<EventHandler<()>>,
    full_case_settings_panel: Option<Element>,
    hardware_split: bool,
    hardware_wired: bool,
) -> ChromeGuideSlots {
    let show_project_preview = guide.stage == SetupGuideStage::Project;
    let panel = rsx! {
        section {
            class: "absolute inset-y-0 left-0 z-24 flex w-[min(380px,calc(100vw-32px))] max-w-[calc(100%-16px)] flex-col overflow-hidden border-r border-border-strong bg-card shadow-[8px_0_24px_rgb(0_0_0/16%)] [&>[role=alert]]:mx-4 [&>[role=alert]]:mt-3 [&>[role=alert]]:text-destructive max-[760px]:z-40 max-[760px]:w-[min(380px,calc(100vw-16px))]",
            aria_label: "Keyboard setup",
            if let Some(on_back) = on_back_to_guide {
                aside {
                    class: "flex min-h-0 min-w-0 flex-1 flex-col bg-card p-4 [&>header]:flex [&>header]:items-center [&>header]:gap-3 [&>header]:pb-4 [&>header_h2]:m-0 [&>header_h2]:text-lg",
                    aria_label: "Full case settings",
                    header {
                        Button {
                            variant: ButtonVariant::Secondary,
                            class: "max-[960px]:h-control-touch [@media(pointer:coarse)]:h-control-touch",
                            aria_label: "Back to setup guide",
                            onclick: move |_| on_back.call(()),
                            boardstudio_web_ui_shared::ui::icons::ArrowLeft { class: "size-5" }
                            "Back to guide"
                        }
                        h2 { "Case settings" }
                    }
                    div { class: "min-h-0 min-w-0 overflow-y-auto",
                        if let Some(full_panel) = full_case_settings_panel {
                            {full_panel}
                        }
                    }
                }
            } else {
                if let Some(message) = guide_error {
                    FieldError { "{message}" }
                }
                ProjectSetupGuide { ..guide }
            }
        }
    };
    ChromeGuideSlots {
        active: true,
        panel: Some(panel),
        project_preview: show_project_preview.then(|| {
            rsx! {
                SetupHardwarePreview { split: hardware_split, wired: hardware_wired }
            }
        }),
        empty_board: None,
    }
}

#[cfg(test)]
mod behavior_tests;
