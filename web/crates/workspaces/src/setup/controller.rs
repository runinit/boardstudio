//! Setup Guide session state, wiring auto-materialization, and `ChromeGuideSlots` composition.
use boardstudio_web_ui_model::{
    Workspace,
    setup_guide::{SetupGuidePreferences, SetupGuideStage},
};

#[cfg(target_arch = "wasm32")]
use super::guide_ui::{
    ProjectSetupGuide, SetupHardwarePreview, activate_stage, focus_settings, read_preferences,
    reveal_panels, write_preferences,
};
#[cfg(target_arch = "wasm32")]
use super::project_name::{SetupProjectNameEdit, use_setup_project_name};
#[cfg(target_arch = "wasm32")]
use crate::runtime::Runtime;
#[cfg(target_arch = "wasm32")]
use boardstudio_application::{EditResolver, Resolution, SelectionMode, SessionEpoch};
#[cfg(target_arch = "wasm32")]
use boardstudio_core_mechanical::electrical::materialize;
#[cfg(target_arch = "wasm32")]
use boardstudio_model::model::EditOperation;
#[cfg(target_arch = "wasm32")]
use boardstudio_web_ui_model::{
    selection::SelectionAdapter,
    setup_guide::{GuideReveal, SetupGuidePreferencesSignal, stage_statuses},
    state::{SetupGuideRequest, WorkspaceState},
    use_app_store,
    wiring::PcbWiringResolution,
};
#[cfg(target_arch = "wasm32")]
use boardstudio_web_ui_shared::{
    panels::{PanelSettings, WorkspacePanelSettings},
    pcb_wiring::SharedPcbWiring,
    ui::{
        button::{Button, ButtonVariant},
        field::FieldError,
    },
    workspace_chrome::ChromeGuideSlots,
};
#[cfg(target_arch = "wasm32")]
use dioxus::prelude::*;
#[cfg(target_arch = "wasm32")]
use std::{cell::RefCell, collections::BTreeSet, rc::Rc};
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::JsCast;
#[cfg(target_arch = "wasm32")]
use web_sys::HtmlElement;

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

#[cfg(target_arch = "wasm32")]
#[derive(Clone, Copy)]
pub struct SetupWorkspaceState {
    guide_preferences: Signal<Option<SetupGuidePreferences>>,
}

#[cfg(target_arch = "wasm32")]
pub fn use_setup_workspace_state(
    runtime: Rc<Runtime>,
    mut created_req: Signal<Option<SetupGuideRequest>>,
    objects_open: Signal<bool>,
    inspect_open: Signal<bool>,
    objects_settings: Signal<PanelSettings>,
    inspector_settings: Signal<PanelSettings>,
) -> SetupWorkspaceState {
    let fallback_prefs = use_signal(|| None::<SetupGuidePreferences>);
    let mut guide_prefs = try_use_context::<SetupGuidePreferencesSignal>()
        .map(|sig| sig.0)
        .unwrap_or(fallback_prefs);
    use_context_provider(|| SetupGuidePreferencesSignal(guide_prefs));
    let created = created_req();
    let store = use_app_store();
    let _ = store.snapshot_meta.read();
    let project_id = store
        .document
        .read()
        .as_ref()
        .map(|doc| doc.id.clone())
        .or_else(|| {
            runtime
                .model()
                .accepted
                .as_ref()
                .map(|s| s.document.id.clone())
        });
    let mut workspace = use_context::<WorkspaceState>().0;
    let consumed = use_hook(|| Rc::new(RefCell::new(BTreeSet::<String>::new())));
    use_effect(use_reactive!(|project_id, created| {
        let Some(pid) = project_id.as_ref() else {
            return;
        };
        if let Some(req) = created.as_ref().filter(|r| r.project_id == *pid) {
            if consumed.borrow_mut().insert(req.request_id.clone()) {
                let stage = if req.start_at_project {
                    SetupGuideStage::Project
                } else {
                    guide_prefs()
                        .filter(|p| p.project_id == *pid)
                        .map(|p| p.current_stage)
                        .unwrap_or_else(|| read_preferences(pid).current_stage)
                };
                let next = SetupGuidePreferences {
                    project_id: pid.clone(),
                    open: true,
                    current_stage: stage,
                };
                write_preferences(&next);
                guide_prefs.set(Some(next));
                if req.start_at_project {
                    workspace.set(Workspace::Layout);
                }
                reveal_panels(
                    GuideReveal::Guide,
                    objects_open,
                    inspect_open,
                    objects_settings,
                    inspector_settings,
                );
                created_req.set(None);
            }
        } else if guide_prefs().as_ref().is_none_or(|p| p.project_id != *pid) {
            let prefs = read_preferences(pid);
            if prefs.open {
                reveal_panels(
                    GuideReveal::Guide,
                    objects_open,
                    inspect_open,
                    objects_settings,
                    inspector_settings,
                );
            }
            write_preferences(&prefs);
            guide_prefs.set(Some(prefs));
        }
    }));
    SetupWorkspaceState {
        guide_preferences: guide_prefs,
    }
}

#[cfg(target_arch = "wasm32")]
impl SetupWorkspaceState {
    pub fn guide_preferences(self) -> Signal<Option<SetupGuidePreferences>> {
        self.guide_preferences
    }

    pub fn set_guide_preferences(&self, p: Option<SetupGuidePreferences>) {
        if let Some(prefs) = p.as_ref() {
            write_preferences(prefs);
        }
        let mut s = self.guide_preferences;
        s.set(p);
    }

    pub fn update_guide_stage(&self, project_id: &str, stage: SetupGuideStage) -> bool {
        let Some(mut p) = self
            .guide_preferences
            .read()
            .clone()
            .filter(|p| p.project_id == project_id)
        else {
            return false;
        };
        p.current_stage = stage;
        p.open = true;
        self.set_guide_preferences(Some(p));
        true
    }

    pub fn dismiss_guide(&self, project_id: &str) {
        let Some(mut p) = self
            .guide_preferences
            .peek()
            .as_ref()
            .filter(|p| p.project_id == project_id)
            .cloned()
        else {
            return;
        };
        p.open = false;
        self.set_guide_preferences(Some(p));
    }
}

#[cfg(target_arch = "wasm32")]
#[derive(Clone)]
pub struct SetupGuideControllerInput {
    pub created_request: Signal<Option<SetupGuideRequest>>,
    pub requested_workspace_panel: Signal<Option<Workspace>>,
    pub hide_for_layout_overlay: bool,
    pub hide_for_controller_picker: bool,
    pub has_matrix: bool,
    pub matrix_count: usize,
    pub can_open_matrix_setup: bool,
    pub placing_matrix: bool,
    pub on_open_matrix_setup: EventHandler<()>,
}

#[cfg(target_arch = "wasm32")]
#[derive(Clone, Default)]
pub struct SetupGuideFeaturePanels {
    pub project_controls: Option<Element>,
    pub matrix_setup: Option<Element>,
    pub case_basics: Option<Element>,
    pub full_case_settings_panel: Option<Element>,
    pub controller_picker: Option<Element>,
    pub has_matrix: bool,
    pub on_open_matrix_setup: Option<EventHandler<()>>,
    pub on_choose_controller: Option<EventHandler<()>>,
    pub hardware_split: bool,
    pub hardware_wired: bool,
}

#[cfg(target_arch = "wasm32")]
#[derive(Clone)]
pub struct SetupGuideController {
    pub active: bool,
    pub project_stage_active: bool,
    pub full_case_settings: Signal<bool>,
    pub preferences: Signal<Option<SetupGuidePreferences>>,
    pub state: SetupWorkspaceState,
    pub setup_wiring_error: Signal<Option<String>>,
    guide: Option<SetupGuidePreferences>,
    active_workspace: Workspace,
    has_matrix: bool,
    guide_stage_readiness: [bool; 5],
    guide_stage_detail: String,
    name_value: String,
    name_failure: Option<String>,
    on_name_change: Callback<String>,
    on_name_commit: Callback<()>,
    on_stage_change: EventHandler<SetupGuideStage>,
    on_open_workspace: EventHandler<Workspace>,
    on_dismiss: EventHandler<()>,
    on_finish: EventHandler<()>,
}

#[cfg(target_arch = "wasm32")]
pub fn use_setup_guide_controller(input: SetupGuideControllerInput) -> SetupGuideController {
    let store = use_app_store();
    let runtime = store.runtime();
    let adapter = use_context::<SelectionAdapter>();
    let panel_settings = use_context::<WorkspacePanelSettings>();
    let shared_wiring = try_use_context::<SharedPcbWiring>();
    let objects_open = store.panels.objects_open;
    let inspect_open = store.panels.inspector_open;
    let objects_panel_settings = panel_settings.objects;
    let inspector_panel_settings = panel_settings.inspector;

    let setup_state = use_setup_workspace_state(
        runtime.clone(),
        input.created_request,
        objects_open,
        inspect_open,
        objects_panel_settings,
        inspector_panel_settings,
    );
    let name_edit: SetupProjectNameEdit = use_setup_project_name(runtime.clone());
    let mut setup_wiring_error = use_signal(|| None::<String>);
    let mut full_case_settings = use_signal(|| false);

    let guide_preferences = setup_state.guide_preferences();
    let guide_wiring_active = guide_preferences().as_ref().is_some_and(|guide| guide.open);
    // Read the shared solve only while the guide is open; a disabled read
    // never subscribes this session to wiring resolution changes.
    let resolution = shared_wiring
        .as_ref()
        .map_or(PcbWiringResolution::Idle, |wiring| {
            wiring.current_resolution(&runtime, guide_wiring_active)
        });

    use_effect(use_reactive((&guide_preferences(), &resolution), {
        let runtime = runtime.clone();
        move |(guide, resolution)| {
            if !guide
                .as_ref()
                .is_some_and(|guide| guide.open && guide.current_stage == SetupGuideStage::Wiring)
            {
                return;
            }
            let PcbWiringResolution::Current { identity, plan } = resolution else {
                return;
            };
            let Some(accepted) = runtime.model().accepted else {
                return;
            };
            if identity.token != accepted.token
                || plan.controller_part_id.is_none()
                || plan
                    .diagnostics
                    .iter()
                    .any(|finding| finding.severity == "error")
            {
                return;
            }
            let mut proposal = (*accepted.document).clone();
            if let Err(error) = materialize(&mut proposal, &plan) {
                setup_wiring_error.set(Some(error));
                return;
            }
            setup_wiring_error.set(None);
            if proposal == *accepted.document {
                return;
            }
            let _ = runtime.commit(
                "Setup wiring",
                EditResolver::new("setup-wiring", move |current| {
                    if current.token != identity.token {
                        return Resolution::Retire(
                            "The board changed while wiring was being prepared.".into(),
                        );
                    }
                    Resolution::submit(
                        vec![identity.scope.board_id.clone()],
                        EditOperation::ReplaceDocument {
                            document: Box::new(proposal.clone()),
                        },
                    )
                }),
            );
        }
    }));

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
    let workspace = store.workspace;
    let active_workspace = workspace();

    let (project_id, session_epoch, document_name, board_id) = match (&snapshot, &resolved_document)
    {
        (Some(snap), Some(doc)) => (
            doc.id.clone(),
            snap.session_epoch,
            doc.name.clone(),
            model.active_board_id.clone(),
        ),
        (Some(snap), None) => (
            snap.document.id.clone(),
            snap.session_epoch,
            snap.document.name.clone(),
            model.active_board_id.clone(),
        ),
        (None, _) => (String::new(), SessionEpoch(0), String::new(), String::new()),
    };

    let auto_open_project_id = project_id.clone();
    let on_open_matrix = input.on_open_matrix_setup;
    use_effect(use_reactive(
        (
            &guide_preferences(),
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

    let guide = (!project_id.is_empty())
        .then(|| {
            active_guide_preferences(
                guide_preferences(),
                &project_id,
                active_workspace,
                input.hide_for_layout_overlay,
                input.hide_for_controller_picker,
            )
        })
        .flatten();
    let active = guide.is_some();
    let project_stage_active = guide
        .as_ref()
        .is_some_and(|preferences| preferences.current_stage == SetupGuideStage::Project);

    let on_stage_change = {
        let project_id = project_id.clone();
        let mut adapter = adapter.clone();
        let runtime = runtime.clone();
        let requested_workspace_panel = input.requested_workspace_panel;
        use_callback(move |stage: SetupGuideStage| {
            if project_id.is_empty() || !setup_state.update_guide_stage(&project_id, stage) {
                return;
            }
            activate_stage(
                stage,
                workspace,
                requested_workspace_panel,
                objects_open,
                inspect_open,
                objects_panel_settings,
                inspector_panel_settings,
            );
            adapter.selected_context.set(None);
            adapter.anchor_scope.set(None);
            let _ = runtime.select_parts(Vec::new(), Vec::new(), SelectionMode::Replace);
        })
    };

    let on_open_workspace = {
        let project_id = project_id.clone();
        let mut adapter = adapter;
        let runtime = runtime;
        let mut workspace_sig = workspace;
        use_callback(move |target: Workspace| {
            if target == Workspace::Case {
                full_case_settings.set(true);
                workspace_sig.set(Workspace::Case);
                return;
            }
            workspace_sig.set(target);
            reveal_panels(
                GuideReveal::Settings,
                objects_open,
                inspect_open,
                objects_panel_settings,
                inspector_panel_settings,
            );
            let focus_runtime = runtime.clone();
            let focus_project_id = project_id.clone();
            spawn(async move {
                gloo_timers::future::TimeoutFuture::new(0).await;
                if *workspace_sig.peek() == target
                    && focus_runtime
                        .model()
                        .accepted
                        .as_ref()
                        .is_some_and(|snapshot| snapshot.document.id == focus_project_id)
                {
                    focus_settings(target);
                }
            });
            adapter.selected_context.set(None);
            adapter.anchor_scope.set(None);
            let _ = runtime.select_parts(Vec::new(), Vec::new(), SelectionMode::Replace);
        })
    };

    let on_dismiss = {
        let project_id = project_id.clone();
        use_callback(move |()| {
            if let Some(main) = web_sys::window()
                .and_then(|window| window.document())
                .and_then(|document| document.get_element_by_id("m1-workbench"))
                .and_then(|element| element.dyn_into::<HtmlElement>().ok())
            {
                let options = web_sys::FocusOptions::new();
                options.set_prevent_scroll(true);
                let _ = main.focus_with_options(&options);
            }
            if !project_id.is_empty() {
                setup_state.dismiss_guide(&project_id);
            }
        })
    };

    let on_finish = {
        let project_id = project_id.clone();
        let mut workspace_sig = workspace;
        use_callback(move |()| {
            workspace_sig.set(Workspace::Layout);
            if !project_id.is_empty() {
                setup_state.dismiss_guide(&project_id);
            }
        })
    };

    let (guide_stage_readiness, guide_stage_detail) = match (&guide, &snapshot) {
        (Some(preferences), Some(snap)) => {
            let doc = resolved_document.as_deref().unwrap_or(&snap.document);
            let statuses = stage_statuses(
                doc,
                &board_id,
                &snap.scene,
                match &resolution {
                    PcbWiringResolution::Current { identity, plan }
                        if identity.scope.document_id == doc.id
                            && identity.scope.board_id == board_id
                            && identity.scope.instance_id.is_none()
                            && identity.token == snap.token
                            && identity.revision == doc.revision =>
                    {
                        Some(plan.as_ref())
                    }
                    _ => None,
                },
            );
            let index = match preferences.current_stage {
                SetupGuideStage::Project => 0,
                SetupGuideStage::Layout => 1,
                SetupGuideStage::Wiring => 2,
                SetupGuideStage::Case => 3,
                SetupGuideStage::Review => 4,
            };
            (
                statuses.each_ref().map(|status| status.ready),
                statuses[index].detail.clone(),
            )
        }
        _ => ([false; 5], String::new()),
    };

    let name_value = if project_id.is_empty() {
        String::new()
    } else {
        name_edit.name_value(session_epoch, &project_id, &document_name)
    };
    let name_failure = if project_id.is_empty() {
        None
    } else {
        name_edit.failure_message(session_epoch, &project_id)
    };

    SetupGuideController {
        active,
        project_stage_active,
        full_case_settings,
        preferences: guide_preferences,
        state: setup_state,
        setup_wiring_error,
        guide,
        active_workspace,
        has_matrix: input.has_matrix,
        guide_stage_readiness,
        guide_stage_detail,
        name_value,
        name_failure,
        on_name_change: name_edit.on_change,
        on_name_commit: name_edit.on_commit,
        on_stage_change,
        on_open_workspace,
        on_dismiss,
        on_finish,
    }
}

#[cfg(target_arch = "wasm32")]
impl SetupGuideController {
    /// Build `ChromeGuideSlots` from the page shell's feature-crate panel elements.
    pub fn chrome_slots(&self, panels: SetupGuideFeaturePanels) -> ChromeGuideSlots {
        let Some(preferences) = self.guide.clone() else {
            return ChromeGuideSlots::default();
        };
        let mut full_case_settings = self.full_case_settings;
        let show_full_case = full_case_settings() && self.active_workspace == Workspace::Case;
        let name_failure = self.name_failure.clone();
        let has_matrix = self.has_matrix || panels.has_matrix;
        let project_controls = (preferences.current_stage == SetupGuideStage::Project)
            .then_some(panels.project_controls)
            .flatten();
        let controller_picker = (preferences.current_stage == SetupGuideStage::Wiring)
            .then_some(panels.controller_picker)
            .flatten();

        let panel = rsx! {
            section {
                class: "absolute inset-y-0 left-0 z-24 flex w-[min(380px,calc(100vw-32px))] max-w-[calc(100%-16px)] flex-col overflow-hidden border-r border-border-strong bg-card shadow-[8px_0_24px_rgb(0_0_0/16%)] [&>[role=alert]]:mx-4 [&>[role=alert]]:mt-3 [&>[role=alert]]:text-destructive max-[760px]:z-40 max-[760px]:w-[min(380px,calc(100vw-16px))]",
                aria_label: "Keyboard setup",
                if show_full_case {
                    aside {
                        class: "flex min-h-0 flex-1 flex-col bg-card p-4 [&>header]:flex [&>header]:items-center [&>header]:gap-3 [&>header]:pb-4 [&>header_h2]:m-0 [&>header_h2]:text-lg",
                        aria_label: "Full case settings",
                        header {
                            Button {
                                variant: ButtonVariant::Secondary,
                                class: "max-[960px]:h-control-touch [@media(pointer:coarse)]:h-control-touch",
                                aria_label: "Back to setup guide",
                                onclick: move |_| full_case_settings.set(false),
                                svg { width: "20", height: "20", view_box: "0 0 24 24", fill: "none", stroke: "currentColor", stroke_width: "1.8", "aria-hidden": "true",
                                    path { d: "M19 12H5m7-7-7 7 7 7" }
                                }
                                "Back to guide"
                            }
                            h2 { "Case settings" }
                        }
                        div { class: "min-h-0 overflow-y-auto",
                            if let Some(full_panel) = panels.full_case_settings_panel {
                                {full_panel}
                            }
                        }
                    }
                } else {
                    if let Some(message) = name_failure {
                        FieldError { "{message}" }
                    }
                    ProjectSetupGuide {
                        stage: preferences.current_stage,
                        stage_readiness: self.guide_stage_readiness,
                        stage_detail: self.guide_stage_detail.clone(),
                        project_name: self.name_value.clone(),
                        on_name_change: self.on_name_change,
                        on_name_commit: self.on_name_commit,
                        on_stage_change: self.on_stage_change,
                        on_open_workspace: self.on_open_workspace,
                        on_open_matrix_setup: panels.on_open_matrix_setup,
                        matrix_setup: panels.matrix_setup,
                        case_basics: panels.case_basics,
                        controller_picker,
                        has_matrix,
                        on_choose_controller: panels.on_choose_controller,
                        on_dismiss: self.on_dismiss,
                        on_finish: self.on_finish,
                        project_controls,
                    }
                }
            }
        };

        let project_preview = self.project_stage_active.then(|| {
            rsx! {
                SetupHardwarePreview {
                    split: panels.hardware_split,
                    wired: panels.hardware_wired,
                }
            }
        });

        ChromeGuideSlots {
            active: true,
            panel: Some(panel),
            project_preview,
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::active_guide_preferences;
    use boardstudio_web_ui_model::{
        Workspace,
        setup_guide::{SetupGuidePreferences, SetupGuideStage},
    };

    #[test]
    fn active_guide_preferences_respects_project_open_and_overlay_guards() {
        let prefs = SetupGuidePreferences {
            project_id: "proj-1".into(),
            open: true,
            current_stage: SetupGuideStage::Layout,
        };
        assert!(
            active_guide_preferences(
                Some(prefs.clone()),
                "proj-1",
                Workspace::Layout,
                false,
                false
            )
            .is_some()
        );
        assert!(
            active_guide_preferences(
                Some(prefs.clone()),
                "proj-2",
                Workspace::Layout,
                false,
                false
            )
            .is_none()
        );
        assert!(
            active_guide_preferences(
                Some(prefs.clone()),
                "proj-1",
                Workspace::Layout,
                true,
                false
            )
            .is_none()
        );
        assert!(
            active_guide_preferences(Some(prefs.clone()), "proj-1", Workspace::Pcb, true, false)
                .is_some()
        );
        assert!(
            active_guide_preferences(Some(prefs), "proj-1", Workspace::Layout, false, true)
                .is_none()
        );
    }
}
