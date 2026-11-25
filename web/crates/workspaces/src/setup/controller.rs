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
use boardstudio_application::{EditResolver, Resolution, SelectionMode, SessionEpoch};
#[cfg(target_arch = "wasm32")]
use boardstudio_core_mechanical::electrical::materialize;
#[cfg(target_arch = "wasm32")]
use boardstudio_model::model::EditOperation;
#[cfg(target_arch = "wasm32")]
use boardstudio_web_ui_model::{
    selection::SelectionAdapter,
    setup_guide::{GuideReveal, SetupGuidePreferencesSignal, SetupWiringError, stage_readiness},
    state::{SetupGuideRequest, WorkspaceState},
    use_app_store,
    wiring::PcbWiringResolution,
};
#[cfg(target_arch = "wasm32")]
use boardstudio_web_ui_shared::{
    panels::WorkspacePanelSettings,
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

#[cfg(target_arch = "wasm32")]
pub fn use_setup_guide_chrome(input: SetupGuideChromeInput) -> ChromeGuideSlots {
    let store = use_app_store();
    let runtime = store.runtime();
    let adapter = use_context::<SelectionAdapter>();
    let panel_settings = use_context::<WorkspacePanelSettings>();
    let shared_wiring = try_use_context::<SharedPcbWiring>();
    let objects_open = store.panels.objects_open;
    let inspect_open = store.panels.inspector_open;
    let objects_panel_settings = panel_settings.objects;
    let inspector_panel_settings = panel_settings.inspector;

    let fallback_prefs = use_signal(|| None::<SetupGuidePreferences>);
    let mut guide_preferences = try_use_context::<SetupGuidePreferencesSignal>()
        .map(|sig| sig.0)
        .unwrap_or(fallback_prefs);
    use_context_provider(|| SetupGuidePreferencesSignal(guide_preferences));
    let mut created_req = input.created_request;
    let created = created_req();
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
    let mut workspace = use_context::<WorkspaceState>().0;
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

    let consumed = use_hook(|| Rc::new(RefCell::new(BTreeSet::<String>::new())));
    let effect_project_id = (!project_id.is_empty()).then(|| project_id.clone());
    use_effect(use_reactive!(|effect_project_id, created| {
        let Some(pid) = effect_project_id.as_ref() else {
            return;
        };
        if let Some(req) = created.as_ref().filter(|r| r.project_id == *pid) {
            if consumed.borrow_mut().insert(req.request_id.clone()) {
                let stage = if req.start_at_project {
                    SetupGuideStage::Project
                } else {
                    guide_preferences()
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
                guide_preferences.set(Some(next));
                if req.start_at_project {
                    workspace.set(Workspace::Layout);
                } else if stage == SetupGuideStage::Case {
                    workspace.set(Workspace::Case);
                }
                reveal_panels(
                    GuideReveal::Guide,
                    objects_open,
                    inspect_open,
                    objects_panel_settings,
                    inspector_panel_settings,
                );
                created_req.set(None);
            }
        } else if guide_preferences()
            .as_ref()
            .is_none_or(|p| p.project_id != *pid)
        {
            let prefs = read_preferences(pid);
            if prefs.open {
                if prefs.current_stage == SetupGuideStage::Case {
                    workspace.set(Workspace::Case);
                }
                reveal_panels(
                    GuideReveal::Guide,
                    objects_open,
                    inspect_open,
                    objects_panel_settings,
                    inspector_panel_settings,
                );
            }
            write_preferences(&prefs);
            guide_preferences.set(Some(prefs));
        }
    }));

    let name_edit: SetupProjectNameEdit = use_setup_project_name(runtime.clone());
    let fallback_wiring_error = use_signal(|| None::<String>);
    let mut setup_wiring_error = try_use_context::<SetupWiringError>()
        .map(|slot| slot.0)
        .unwrap_or(fallback_wiring_error);
    let mut full_case_settings = use_signal(|| false);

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

    let on_stage_change = {
        let project_id = project_id.clone();
        let mut adapter = adapter.clone();
        let runtime = runtime.clone();
        let requested_workspace_panel = input.requested_workspace_panel;
        use_callback(move |stage: SetupGuideStage| {
            let Some(mut prefs) = guide_preferences
                .peek()
                .as_ref()
                .filter(|p| !project_id.is_empty() && p.project_id == project_id)
                .cloned()
            else {
                return;
            };
            prefs.current_stage = stage;
            prefs.open = true;
            write_preferences(&prefs);
            guide_preferences.set(Some(prefs));
            if stage != SetupGuideStage::Case {
                full_case_settings.set(false);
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

    let dismiss_guide = move |project_id: &str| {
        let mut full_case = full_case_settings;
        full_case.set(false);
        let mut prefs_sig = guide_preferences;
        let current = prefs_sig
            .peek()
            .as_ref()
            .filter(|p| !project_id.is_empty() && p.project_id == project_id)
            .cloned();
        if let Some(mut prefs) = current {
            prefs.open = false;
            write_preferences(&prefs);
            prefs_sig.set(Some(prefs));
        }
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
            dismiss_guide(&project_id);
        })
    };

    let on_finish = {
        let project_id = project_id.clone();
        let mut workspace_sig = workspace;
        use_callback(move |()| {
            workspace_sig.set(Workspace::Layout);
            dismiss_guide(&project_id);
        })
    };

    let Some(preferences) = guide else {
        return ChromeGuideSlots::default();
    };
    let guide_stage_readiness = snapshot.as_ref().map_or([false; 5], |snap| {
        let doc = resolved_document.as_deref().unwrap_or(&snap.document);
        stage_readiness(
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
        )
    });
    let name_value = name_edit.name_value(session_epoch, &project_id, &document_name);
    let guide_error = name_edit
        .failure_message(session_epoch, &project_id)
        .or(setup_wiring_error());
    let show_full_case = full_case_settings() && active_workspace == Workspace::Case;
    let project_controls = (preferences.current_stage == SetupGuideStage::Project)
        .then_some(input.project_controls)
        .flatten();
    let controller_picker = (preferences.current_stage == SetupGuideStage::Wiring)
        .then_some(input.controller_picker)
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
                        if let Some(full_panel) = input.full_case_settings_panel {
                            {full_panel}
                        }
                    }
                }
            } else {
                if let Some(message) = guide_error {
                    FieldError { "{message}" }
                }
                ProjectSetupGuide {
                    stage: preferences.current_stage,
                    stage_readiness: guide_stage_readiness,
                    project_name: name_value,
                    on_name_change: name_edit.on_change,
                    on_name_commit: name_edit.on_commit,
                    on_stage_change,
                    on_open_workspace,
                    on_open_matrix_setup: input.can_open_matrix_setup.then_some(input.on_open_matrix_setup),
                    matrix_setup: input.matrix_setup,
                    case_basics: input.case_basics,
                    controller_picker,
                    has_matrix: input.matrix_count > 0,
                    on_choose_controller: input.on_choose_controller,
                    on_dismiss,
                    on_finish,
                    project_controls,
                }
            }
        }
    };

    let project_preview = (preferences.current_stage == SetupGuideStage::Project).then(|| {
        rsx! {
            SetupHardwarePreview {
                split: input.hardware_split,
                wired: input.hardware_wired,
            }
        }
    });

    ChromeGuideSlots {
        active: true,
        panel: Some(panel),
        project_preview,
        empty_board: None,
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
