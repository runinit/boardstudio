//! Canvas lifetime and case controls consume immutable session snapshots.
use crate::runtime::{CadScene, Runtime};
use crate::shared_viewer::{CaseViewport, CaseViewportSource};
use crate::viewport_camera::current_exact_case;
use boardstudio_application::{Durability, GenerationStatus};
use boardstudio_web_ui_model::use_app_store;
use boardstudio_web_ui_shared::inspector_primitives::{
    SectionHeading, StatusBadgeTone, SummaryCard,
};
use boardstudio_web_ui_shared::ui::{
    alert::{Alert, AlertDescription, AlertVariant},
    button::{Button, ButtonVariant},
    checkbox::{Checkbox, CheckboxState},
    collapsible::{Collapsible, CollapsibleContent, CollapsibleTrigger},
    field::FieldLabel,
};
use boardstudio_web_ui_shared::viewport_3d::{
    AssemblyView, CameraViewPreset, RenderMode, TransientView, Viewport3dControlBridge,
};
use dioxus::prelude::*;
use std::rc::Rc;

/// Case-scoped transient 3D view state (`Assembled | Exploded | Section`, render
/// mode, hidden lines) shared strictly between [`CaseToolbar`] and `CaseViewport`.
#[derive(Clone, Copy)]
pub(crate) struct CaseTransientView(pub Signal<TransientView>);

use crate::case_generation_lifecycle::{
    AutomaticCaseGeneration, CaseGenerationOwner, CaseGeometryStatus, case_generation_title,
};

/// Compact `Case > Settings` build readiness summary card backed by the shared Case actions.
#[component]
pub(crate) fn CaseBuildReadinessCard(generation_ready: bool) -> Element {
    let Some(actions) = use_case_actions(Some(generation_ready)) else {
        return rsx! {};
    };
    let (badge, badge_tone) = actions.build_badge();
    let on_generate = actions.on_generate;
    let on_cancel = actions.on_cancel;
    rsx! {
        section { class: "od-panel-section", "aria-label": "Build readiness", tabindex: "-1",
            SectionHeading {
                title: "Build readiness".to_owned(),
            }
            SummaryCard {
                title: "Case geometry".to_owned(),
                badge,
                badge_tone,
                subtitle: actions.title,
                class: "mb-0".to_owned(),
                if actions.generation_busy {
                    Button {
                        variant: ButtonVariant::Secondary,
                        button_type: "button",
                        class: "mt-2 justify-self-start",
                        onclick: move |_| on_cancel.call(()),
                        "Cancel generation"
                    }
                } else {
                    Button {
                        variant: ButtonVariant::Secondary,
                        button_type: "button",
                        class: "mt-2 justify-self-start",
                        disabled: !actions.generation_ready,
                        onclick: move |_| on_generate.call(()),
                        if actions.has_reusable_result { "Regenerate geometry" } else { "Generate geometry" }
                    }
                }
            }
        }
    }
}

#[component]
pub(crate) fn CaseBuildOutputCard(
    generation_ready: bool,
    on_open_settings: EventHandler<()>,
) -> Element {
    let Some(actions) = use_case_actions(Some(generation_ready)) else {
        return rsx! {};
    };
    let (badge, badge_tone) = actions.build_badge();
    rsx! {
        section { class: "od-panel-section", "aria-label": "Build output",
            SectionHeading { title: "Build output".to_owned() }
            SummaryCard {
                title: "Case geometry".to_owned(),
                badge,
                badge_tone,
                subtitle: actions.title,
                class: "mb-0".to_owned(),
                Button {
                    variant: ButtonVariant::Secondary,
                    button_type: "button",
                    class: "mt-2 justify-self-start",
                    onclick: move |_| on_open_settings.call(()),
                    "Open build controls"
                }
            }
        }
    }
}

/// Shared Case generation/export action state (ADR-0016 export ownership).
///
/// Both [`CaseToolbar`] and [`CasePanel`] read the same context signals through
/// [`use_case_actions`]. This hook performs no effects: the automatic-generation
/// effect lives only in `CasePanel`, so surfacing these controls in the
/// stationary toolbar never double-dispatches generation.
#[derive(Clone)]
struct CaseActions {
    live_preview: Signal<bool>,
    automatic_generation: Signal<AutomaticCaseGeneration>,
    generation_owner: Option<CaseGenerationOwner>,
    generation_ready: bool,
    generation_busy: bool,
    saved: bool,
    generation_enabled: bool,
    has_reusable_result: bool,
    mechanical_export_configured: bool,
    mechanical_export_ready: bool,
    current_scene: Option<Rc<CadScene>>,
    title: String,
    on_generate: Callback<()>,
    on_cancel: Callback<()>,
    on_export: Callback<()>,
    on_toggle_live_preview: Callback<CheckboxState>,
}

impl CaseActions {
    fn build_badge(&self) -> (String, StatusBadgeTone) {
        let (label, tone) = if self.generation_busy {
            ("Generating…", StatusBadgeTone::Neutral)
        } else if !self.saved {
            ("Saving…", StatusBadgeTone::Neutral)
        } else if self.has_reusable_result {
            ("Current", StatusBadgeTone::Ready)
        } else if self.generation_ready {
            ("Needs build", StatusBadgeTone::Warn)
        } else {
            ("Setup needed", StatusBadgeTone::Neutral)
        };
        (label.to_owned(), tone)
    }
}

fn use_case_actions(generation_ready_override: Option<bool>) -> Option<CaseActions> {
    let runtime = use_context::<Rc<Runtime>>();
    let instance_selection = use_context::<crate::InstanceSelection>();
    let mechanical_settings_slot =
        try_use_context::<crate::mechanical_settings::MechanicalSettingsSlot>();
    let store = use_app_store();
    let case_generation = use_context::<crate::CaseGenerationState>();
    let live_preview = case_generation.live_preview;
    let automatic_generation = case_generation.automatic;

    // Targeted subscriptions replacing the blanket runtime-version read.
    let _document = store.document.read().clone();
    let _scene = store.scene.read().clone();
    let _cad_scene_slice = store.previews.cad_scene.read().clone();
    let durability = (store.durability)();
    let generation_status = (store.generation)();
    let current_scope = (store.scope)();
    let snapshot_meta = (store.snapshot_meta)();
    let saved = snapshot_meta.is_some_and(|meta| {
        durability
            == Durability::Saved {
                revision: meta.revision,
            }
    });
    // Only read the reactive slot when no direct override was supplied — reading
    // a ReactiveSlot inside the component that owns it creates a render loop.
    let generation_ready = generation_ready_override.unwrap_or_else(|| {
        mechanical_settings_slot.is_some_and(|slot| slot.current().generation_ready)
    }) && saved;
    let model = runtime.model();
    let generation_owner = model.accepted.as_ref().and_then(|snapshot| {
        current_scope.clone().map(|scope| CaseGenerationOwner {
            scope,
            token: snapshot.token,
            revision: snapshot.document.revision,
        })
    });
    let generation_busy = matches!(
        generation_status,
        GenerationStatus::Preparing { .. } | GenerationStatus::Running { .. }
    );
    let generation_enabled = automatic_generation.read().enabled();

    // Guarded action callbacks close over render-time context only; every guard
    // re-validates live runtime state at click time (ADR-0016).
    let generate = runtime.clone();
    let generate_selection = instance_selection;
    let on_generate = use_callback(move |()| {
        if generate_selection.is_current(&generate.model())
            && let Some(scope) = generate.scope()
        {
            generate.start_generation(scope);
        }
    });
    let mut cancel_automatic = automatic_generation;
    let cancel_owner = generation_owner.clone();
    let cancel = runtime.clone();
    let on_cancel = use_callback(move |()| {
        if let Some(owner) = cancel_owner.clone()
            && cancel.scope().as_ref() == Some(&owner.scope)
            && cancel
                .model()
                .accepted
                .is_some_and(|accepted| accepted.token == owner.token)
        {
            cancel_automatic.write().record_attempt(owner);
            cancel.cancel_generation();
        }
    });
    let export_mechanical = runtime.clone();
    let export_owner = generation_owner.clone();
    let export_instance_selection = instance_selection;
    let on_export = use_callback(move |()| {
        let model = export_mechanical.model();
        if let Some(owner) = export_owner.as_ref()
            && export_mechanical.scope().as_ref() == Some(&owner.scope)
            && export_instance_selection.is_current(&model)
            && model.accepted.as_ref().is_some_and(|accepted| {
                accepted.token == owner.token
                    && accepted.document.revision == owner.revision
                    && accepted.session_epoch == owner.scope.session_epoch
            })
            && export_mechanical
                .cad_scene()
                .is_some_and(|scene| exact_scene(owner, &scene))
        {
            export_mechanical.export_mechanical();
        }
    });
    let mut toggle_live_preview = live_preview;
    let mut toggle_automatic = automatic_generation;
    let toggle_runtime = runtime.clone();
    let on_toggle_live_preview = use_callback(move |state: CheckboxState| {
        let enabled = bool::from(state);
        toggle_live_preview.set(enabled);
        toggle_automatic.write().set_enabled(enabled);
        if !enabled && generation_busy {
            toggle_runtime.cancel_generation();
        }
    });

    let snapshot = model.accepted.as_ref()?;
    let current_scene = runtime.cad_scene();
    let has_reusable_result = generation_owner
        .as_ref()
        .zip(current_scene.as_deref())
        .is_some_and(|(owner, scene)| exact_scene(owner, scene));
    let mechanical_export_configured = current_scope.as_ref().is_some_and(|scope| {
        boardstudio_web_host::cad_jobs::captured_case_inputs_cached(snapshot, scope)
            .ok()
            .and_then(|captured| {
                captured
                    .0
                    .mechanical
                    .as_ref()
                    .map(|configuration| configuration.board_id == scope.board_id)
            })
            .unwrap_or(false)
    });
    let export_outline_ready = snapshot
        .scene
        .board_readiness
        .iter()
        .find(|item| item.board_id == model.active_board_id)
        .map_or(
            snapshot.document.boards.len() <= 1 && snapshot.scene.readiness.outline,
            |item| item.outline,
        );
    let mechanical_export_ready = mechanical_export_configured
        && generation_ready
        && !generation_busy
        && export_outline_ready
        && has_reusable_result
        && current_scene.as_ref().is_some_and(|scene| {
            scene.mechanical.as_ref().is_some_and(|assembly| {
                assembly.revision == snapshot.document.revision
                    && !assembly.generation_blocked
                    && !assembly.diagnostics.iter().any(|finding| {
                        finding.severity == boardstudio_model::model::Severity::Error
                    })
            })
        });
    let stale = current_scene
        .as_ref()
        .is_some_and(|scene| scene.token != snapshot.token);
    let geometry = if has_reusable_result {
        CaseGeometryStatus::CurrentExact
    } else if stale {
        CaseGeometryStatus::Previous
    } else if current_scene.is_some() {
        CaseGeometryStatus::Preview
    } else {
        CaseGeometryStatus::Missing
    };
    let title = case_generation_title(&model.generation, geometry);
    Some(CaseActions {
        live_preview,
        automatic_generation,
        generation_owner,
        generation_ready,
        generation_busy,
        saved,
        generation_enabled,
        has_reusable_result,
        mechanical_export_configured,
        mechanical_export_ready,
        current_scene,
        title,
        on_generate,
        on_cancel,
        on_export,
        on_toggle_live_preview,
    })
}

/// Unified trigger-row + second-row shelf toolbar for the Case workspace
/// (`Display > | Build > | Camera >`). Shares [`CaseActions`] with [`CasePanel`];
/// the automatic-generation effect stays solely in `CasePanel`.
pub fn use_case_toolbar_parts(
    visible: bool,
    generation_ready: bool,
) -> boardstudio_web_ui_shared::stage_toolbar::StageToolbarParts {
    use boardstudio_web_ui_shared::stage_toolbar::{
        StageToolbarConfig, StageToolbarGroup, render_stage_toolbar, stage_choice_shelf,
        stage_separator, use_stage_toolbar_state,
    };
    let actions = use_case_actions(Some(generation_ready));
    let bridge = try_use_context::<Viewport3dControlBridge>();
    let case_transient = try_use_context::<CaseTransientView>().map(|slot| slot.0);
    let toolbar_state = use_stage_toolbar_state(visible);
    let on_assembly = use_callback(move |assembly: AssemblyView| {
        if let Some(mut transient) = case_transient {
            transient.with_mut(|state| state.assembly = assembly);
        }
    });
    let on_mode = use_callback(move |mode: RenderMode| {
        if let Some(mut transient) = case_transient {
            transient.with_mut(|state| state.mode = mode);
        }
    });
    let Some(actions) = actions else {
        return (rsx! {}, None, false);
    };
    let live_preview_id = format!("case-live-preview-{}", dioxus::core::current_scope_id().0);
    let on_toggle = actions.on_toggle_live_preview;
    let on_generate = actions.on_generate;
    let on_cancel = actions.on_cancel;
    let on_export = actions.on_export;
    let checked = if actions.generation_enabled {
        CheckboxState::Checked
    } else {
        CheckboxState::Unchecked
    };
    let has_generated_bodies = actions
        .current_scene
        .as_ref()
        .is_some_and(|scene| scene.result.bodies.iter().any(|body| body.id != "pcb"));
    let camera_active = bridge
        .as_ref()
        .is_some_and(Viewport3dControlBridge::is_active);
    let active_group = toolbar_state.active();
    let shelf_content = match active_group {
        Some("display") => {
            if let Some(mut transient) = case_transient {
                let view = transient();
                rsx! {
                    if has_generated_bodies {
                        {stage_choice_shelf(
                            "Mechanical assembly view",
                            Some(view.assembly),
                            &[
                                ("Assembled", AssemblyView::Assembled),
                                ("Exploded", AssemblyView::Exploded),
                                ("Section", AssemblyView::Section),
                            ],
                            on_assembly,
                        )}
                        {stage_separator()}
                    }
                    {stage_choice_shelf(
                        "Display mode",
                        Some(view.mode),
                        &[
                            ("Shaded", RenderMode::Shaded),
                            ("Wireframe", RenderMode::Wireframe),
                            ("Hybrid", RenderMode::Hybrid),
                        ],
                        on_mode,
                    )}
                    {stage_separator()}
                    button {
                        r#type: "button",
                        class: "layout-toolbar-control",
                        aria_label: "Show hidden lines",
                        aria_pressed: view.show_hidden,
                        onclick: move |_| transient.with_mut(|state| state.show_hidden = !state.show_hidden),
                        "Hidden"
                    }
                }
            } else {
                rsx! {}
            }
        }
        Some("build") => rsx! {
            div { class: "lane-custom",
                FieldLabel { class: "flex flex-none items-center gap-1.5 text-xs whitespace-nowrap text-muted-foreground [@media(pointer:coarse)]:min-h-11", html_for: live_preview_id.clone(),
                    Checkbox {
                        id: live_preview_id.clone(),
                        aria_label: "Live preview",
                        checked: Some(checked),
                        on_checked_change: move |state: CheckboxState| on_toggle.call(state),
                    }
                    span { "Live preview" }
                }
            }
            span { class: "layout-toolbar-sep", "aria-hidden": "true" }
            button {
                r#type: "button",
                class: "layout-toolbar-control",
                disabled: !actions.generation_ready || actions.generation_busy,
                onclick: move |_| on_generate.call(()),
                "Update preview"
            }
            button {
                r#type: "button",
                class: "layout-toolbar-control",
                disabled: !actions.generation_busy,
                onclick: move |_| on_cancel.call(()),
                "Cancel"
            }
            if actions.mechanical_export_configured {
                button {
                    r#type: "button",
                    class: "layout-toolbar-control",
                    disabled: !actions.mechanical_export_ready,
                    onclick: move |_| on_export.call(()),
                    "Export geometry"
                }
            }
        },
        Some("camera") => {
            if let Some(bridge) = bridge {
                rsx! {
                    div { class: "layout-toolbar-controls", role: "group", aria_label: "Assembly camera",
                        for (preset, short) in [
                            (CameraViewPreset::Isometric, "Iso"),
                            (CameraViewPreset::Top, "Top"),
                            (CameraViewPreset::Bottom, "Bottom"),
                        ] {
                            {
                                let bridge_cam = bridge.clone();
                                rsx! {
                                    button {
                                        key: "{preset.as_str()}",
                                        r#type: "button",
                                        class: "layout-toolbar-control",
                                        aria_label: preset.label(),
                                        disabled: !camera_active,
                                        onclick: move |_| { let _ = bridge_cam.view(preset); },
                                        "{short}"
                                    }
                                }
                            }
                        }
                    }
                }
            } else {
                rsx! {}
            }
        }
        _ => rsx! {},
    };
    render_stage_toolbar(StageToolbarConfig {
        group_id: None,
        shelf_id: "m1-case-toolbar-shelf",
        aria_label: "Case commands".to_owned(),
        groups: vec![
            StageToolbarGroup::new("display", "m1-case-display-trigger", "Display"),
            StageToolbarGroup::new("build", "m1-case-build-trigger", "Build"),
            StageToolbarGroup::new("camera", "m1-case-camera-trigger", "Camera"),
        ],
        active_group,
        on_toggle: toolbar_state.on_toggle,
        on_close: toolbar_state.on_close,
        leading: None,
        trailing: None,
        shelf_content,
        visible,
    })
}

/// Inline build strip shown only when the Setup Guide covers the main stage toolbar.
#[component]
pub fn CaseToolbar() -> Element {
    let Some(actions) = use_case_actions(None) else {
        return rsx! {};
    };
    let live_preview_id = format!("case-live-preview-{}", dioxus::core::current_scope_id().0);
    let on_toggle = actions.on_toggle_live_preview;
    let on_generate = actions.on_generate;
    let on_cancel = actions.on_cancel;
    let on_export = actions.on_export;
    let checked = if actions.generation_enabled {
        CheckboxState::Checked
    } else {
        CheckboxState::Unchecked
    };
    rsx! {
        div { class: "flex min-w-0 flex-1 flex-nowrap items-center gap-2", "data-workspace-toolbar": "case",
            FieldLabel { class: "mx-1.5 flex flex-none items-center gap-1.5 text-xs whitespace-nowrap text-muted-foreground [@media(pointer:coarse)]:min-h-11", html_for: live_preview_id.clone(),
                Checkbox {
                    id: live_preview_id.clone(),
                    aria_label: "Live preview",
                    checked: Some(checked),
                    on_checked_change: move |state: CheckboxState| on_toggle.call(state),
                }
                span { "Live preview" }
            }
            button {
                r#type: "button",
                class: "layout-toolbar-control",
                disabled: !actions.generation_ready || actions.generation_busy,
                onclick: move |_| on_generate.call(()),
                "Update preview"
            }
            button {
                r#type: "button",
                class: "layout-toolbar-control",
                disabled: !actions.generation_busy,
                onclick: move |_| on_cancel.call(()),
                "Cancel"
            }
            if actions.mechanical_export_configured {
                button {
                    r#type: "button",
                    class: "layout-toolbar-control",
                    disabled: !actions.mechanical_export_ready,
                    onclick: move |_| on_export.call(()),
                    "Export geometry"
                }
            }
        }
    }
}

#[component]
pub fn CasePanel(
    #[props(default)] generation_ready: Option<bool>,
    #[props(default)] show_inline_controls: bool,
) -> Element {
    let runtime = use_context::<Rc<Runtime>>();
    let store = use_app_store();
    // Targeted subscriptions replacing the blanket runtime-version read. Session
    // slices double as values; preview values below stay live runtime reads
    // (`cad_scene()` lazily rebinds completed results without a notification).
    let _document = store.document.read().clone();
    let _scene = store.scene.read().clone();
    let _cad_scene_slice = store.previews.cad_scene.read().clone();
    let native_preview_slice = store.previews.native_case_preview.read().clone();
    let actions = use_case_actions(generation_ready);
    crate::case_preview_lifecycle::use_native_case_preview(
        runtime.clone(),
        runtime.native_case_preview_key(),
    );
    use_effect(use_reactive((&native_preview_slice.snapshot,), {
        let runtime = runtime.clone();
        move |(snapshot,)| {
            // Only a new accepted preview snapshot starts delivery; unrelated
            // runtime changes must not re-enter the completed batch.
            if let Some(preview) = snapshot {
                let runtime = runtime.clone();
                spawn(async move {
                    if let Err(error) = runtime.deliver_native_case_models(preview.0.clone()).await
                    {
                        runtime.report(format!("Case model delivery failed: {error}"));
                    }
                });
            }
        }
    }));
    let Some(actions) = actions else {
        return rsx! {};
    };
    rsx! {
        CasePanelBody {
            live_preview: actions.live_preview,
            automatic_generation: actions.automatic_generation,
            generation_owner: actions.generation_owner.clone(),
            generation_ready: actions.generation_ready,
            has_reusable_result: actions.has_reusable_result,
            generation_busy: actions.generation_busy,
            title: actions.title.clone(),
            show_inline_controls,
            on_generate: actions.on_generate,
        }
    }
}

/// Mounted only while case actions resolve, so the automatic-generation effect
/// below (which lives in the panel, never in `CaseToolbar`, so the shared
/// `CaseActions` signals never double-dispatch) never runs conditionally.
#[component]
fn CasePanelBody(
    live_preview: Signal<bool>,
    automatic_generation: Signal<AutomaticCaseGeneration>,
    generation_owner: Option<CaseGenerationOwner>,
    generation_ready: bool,
    has_reusable_result: bool,
    generation_busy: bool,
    title: String,
    show_inline_controls: bool,
    on_generate: Callback<()>,
) -> Element {
    let runtime = use_context::<Rc<Runtime>>();
    let store = use_app_store();
    // The store signal invalidates this render. The runtime read can also rebind
    // a completed scene to the current snapshot without publishing a new slice.
    let _cad_scene = store.previews.cad_scene.read();
    let preview = store.previews.native_case_preview.read().clone();
    let _model_delivery_tick = (store.previews.model_delivery_tick)();
    let current_scene = runtime.cad_scene();
    let accepted_preview = preview.snapshot.map(|snapshot| snapshot.0);
    let generation_failed = matches!(
        (store.generation)(),
        GenerationStatus::Blocked { .. }
            | GenerationStatus::Failed { .. }
            | GenerationStatus::Cancelled { .. }
    );
    let blockers = try_use_context::<crate::mechanical_settings::MechanicalSettingsSlot>()
        .and_then(|slot| slot.current().scene.map(|scene| scene.findings));
    let retry_preview = use_callback({
        let runtime = runtime.clone();
        move |()| {
            if let Some((scope, token, revision)) = runtime.native_case_preview_key() {
                let runtime = runtime.clone();
                spawn(async move {
                    let _ = runtime
                        .prepare_native_case_preview(scope, token, revision)
                        .await;
                });
            }
        }
    });
    use_effect(use_reactive(
        (
            &generation_ready,
            &generation_owner,
            &live_preview(),
            &has_reusable_result,
            &generation_busy,
        ),
        {
            let runtime = runtime.clone();
            move |(generation_ready, owner, live, has_reusable_result, generation_busy)| {
                let owner = owner.clone();
                let Some(owner) = owner else { return };
                let accepted_is_current = runtime.scope().as_ref() == Some(&owner.scope)
                    && runtime.model().accepted.as_ref().is_some_and(|accepted| {
                        accepted.token == owner.token
                            && accepted.document.revision == owner.revision
                    });
                let mut generation = automatic_generation;
                let should_start = generation.write().observe(
                    Some(owner.clone()),
                    generation_ready && live && accepted_is_current,
                    has_reusable_result,
                    generation_busy,
                );
                if should_start && !runtime.start_generation(owner.scope.clone()) {
                    generation.write().clear_attempt(&owner);
                }
            }
        },
    ));
    let source = match current_scene {
        Some(scene) => Some(CaseViewportSource::Scene {
            scene,
            pcb_preview: accepted_preview.clone(),
        }),
        None => accepted_preview.clone().map(CaseViewportSource::Preview),
    };
    let model_rows = accepted_preview
        .as_ref()
        .and_then(|preview| runtime.native_model_delivery(preview));
    let viewport = source.map(|source| {
        let scope = source.scope();
        rsx! {
            CaseViewport {
                key: "{scope.session_epoch.0}:{scope.board_id}:{scope.instance_id:?}",
                model_rows: model_rows.clone(),
                source,
            }
        }
    });
    rsx! {
        section { class: "relative flex h-full min-h-0 flex-1 flex-col gap-0 overflow-hidden bg-canvas p-0 [&_h2]:m-0 [&_p]:m-0", "aria-label": "Case assembly",
            p { class: "order-[9] m-0 flex-none px-3 py-1 text-xs leading-[1.35] text-muted-foreground", role: "status", "aria-live": "polite", "{title}" }
            if generation_failed && generation_ready && !generation_busy {
                Button { variant: ButtonVariant::Secondary, class: "order-[9] self-start", onclick: move |_| on_generate.call(()), "Retry generation" }
            }
            if let Some(findings) = blockers.as_ref().filter(|_| !generation_ready && !generation_failed) {
                for finding in findings.iter().filter(|finding| finding.severity == boardstudio_model::model::Severity::Error) {
                    p { key: "{finding.id}", class: "order-[9] m-0 flex-none px-3 py-1 text-xs text-destructive", role: "alert", "{finding.message}" }
                }
            }
            if preview.pending {
                p { class: "order-[9] m-0 flex-none px-3 py-1 text-xs leading-[1.35] text-muted-foreground", role: "status", "aria-live": "polite", "Preparing the accepted PCB preview…" }
            } else if let Some(error) = preview.error {
                p { class: "order-[9] m-0 flex-none px-3 py-1 text-xs leading-[1.35] text-destructive", role: "alert", "{error}" }
                Button { variant: ButtonVariant::Secondary, class: "order-[9] self-start", onclick: move |_| retry_preview.call(()), "Retry PCB preview" }
            }
            if let Some(preview) = accepted_preview.as_ref()
                && let Some(rows) = model_rows
                && (rows.delivered.len() != preview.preview.models.len() || !rows.failures.is_empty())
            {
                Collapsible { class: "absolute top-[46px] right-3 z-[6] max-w-[min(420px,calc(100%-24px))] border border-border bg-card px-[9px] py-1.5 max-[760px]:top-14 max-[760px]:right-2 max-[760px]:max-w-[calc(100%-16px)]", default_open: false,
                    CollapsibleTrigger { class: "text-xs text-muted-foreground", aria_label: "Board models: {rows.delivered.len()} of {preview.preview.models.len()} decoded", "Board models: {rows.delivered.len()} of {preview.preview.models.len()} decoded" }
                    CollapsibleContent { class: "data-[open=false]:hidden",
                        for failure in rows.failures.iter() {
                            Alert { variant: AlertVariant::Destructive, AlertDescription { "{failure.reference}: {failure.reason}" } }
                        }
                    }
                }
            }
            {viewport}
            if show_inline_controls {
                div { class: "order-10 flex min-w-0 flex-none items-center overflow-x-auto border-t border-border bg-card px-3 py-1.5",
                    CaseToolbar {}
                }
            }
        }
    }
}

fn exact_scene(owner: &CaseGenerationOwner, scene: &CadScene) -> bool {
    current_exact_case(
        owner,
        &scene.scope,
        scene.token,
        scene.snapshot.document.revision,
        scene.prepared.revision,
        scene.exact,
    )
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::case_preview::{accept_native_preview, capture_native_preview};
    use crate::model_delivery::{ModelDeliveryRows, ModelFailure};
    use crate::selection::SelectionAdapter;
    use crate::{ResolvedAppearance, WorkspaceState, use_test_case_generation_state};
    use boardstudio_model::model::{
        PcbModel, PcbPreview, Pose2, PreparedCaseAssemblyIR, Side, Vec2, Vec3,
    };
    use boardstudio_web_runtime::test_support::{TestDoc, new_native_runtime};
    use boardstudio_web_ui_model::{
        Workspace,
        store::{NativeCasePreviewSlice, PreviewSlices, PtrRc, use_app_store_test_provider},
    };
    use dioxus::core::{DynamicNode, Mutation, ScopeId, VirtualDom};
    use std::cell::Cell;

    #[component]
    fn PreviewHost(slices: PtrRc<Cell<Option<PreviewSlices>>>) -> Element {
        let store = use_app_store_test_provider(use_context::<Rc<Runtime>>());
        slices.0.set(Some(store.previews));
        let workspace = use_signal(|| Workspace::Case);
        use_context_provider(|| WorkspaceState(workspace));
        use_context_provider(|| store.instance_selection);
        let selected = use_signal(|| None);
        let anchor = use_signal(|| None);
        use_context_provider(|| SelectionAdapter::new(selected, anchor));
        let appearance = use_memo(|| "dark");
        use_context_provider(|| ResolvedAppearance(appearance));
        use_test_case_generation_state();
        crate::workspace::use_case_workspace_state();
        let live_preview = use_signal(|| false);
        let automatic_generation = use_signal(AutomaticCaseGeneration::new);
        let on_generate = use_callback(|()| {});
        rsx! {
            CasePanelBody {
                live_preview,
                automatic_generation,
                generation_owner: None,
                generation_ready: false,
                has_reusable_result: false,
                generation_busy: false,
                title: "Case".to_owned(),
                show_inline_controls: false,
                on_generate,
            }
        }
    }

    fn component(dom: &VirtualDom, node: &VNode, name: &str) -> Option<(Option<String>, ScopeId)> {
        node.dynamic_nodes
            .iter()
            .enumerate()
            .find_map(|(index, child)| match child {
                DynamicNode::Component(child) => {
                    let scope = child.mounted_scope(index, node, dom)?;
                    if child.name.rsplit("::").next() == Some(name) {
                        Some((node.key.clone(), scope.id()))
                    } else {
                        component(dom, scope.root_node(), name)
                    }
                }
                DynamicNode::Fragment(nodes) => {
                    nodes.iter().find_map(|node| component(dom, node, name))
                }
                _ => None,
            })
    }

    fn publishes_text(dom: &mut VirtualDom, expected: &str) -> bool {
        dom.render_immediate_to_vec()
            .edits
            .iter()
            .any(|change| match change {
                Mutation::CreateTextNode { value, .. } | Mutation::SetText { value, .. } => {
                    value == expected
                }
                _ => false,
            })
    }

    #[test]
    fn panel_updates_preview_delivery_and_scene_without_remounting_the_viewport() {
        let runtime = new_native_runtime();
        let document = TestDoc::new("case-preview")
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 20., y: 16. })
            .build();
        runtime.open_project(document).unwrap();
        let snapshot = runtime.model().accepted.unwrap();
        let scope = runtime.scope().unwrap();
        let revision = snapshot.document.revision;
        let capture = capture_native_preview(&snapshot, &scope, 1, "panel-test".into()).unwrap();
        let preview = PcbPreview {
            revision,
            thickness: 1.6,
            contours: capture.contours.clone(),
            surfaces: vec![],
            holes: vec![],
            models: vec![PcbModel {
                id: "model".into(),
                reference: "J1".into(),
                path: "connector.step".into(),
                pose: Pose2 {
                    at: Vec2::default(),
                    rotation: 0.,
                },
                side: Side::Front,
                offset: Vec3::default(),
                rotation: Vec3::default(),
                scale: Vec3 {
                    x: 1.,
                    y: 1.,
                    z: 1.,
                },
            }],
            diagnostics: vec![],
        };
        let preview = Rc::new(accept_native_preview(capture, preview).unwrap());
        let slices = PtrRc(Rc::new(Cell::new(None)));
        let mut dom = VirtualDom::new_with_props(
            PreviewHost,
            PreviewHostProps {
                slices: slices.clone(),
            },
        );
        dom.provide_root_context(runtime.clone());
        dom.rebuild_to_vec();
        // Drive one store signal at a time so a different preview notification
        // cannot hide a missing subscription in CasePanelBody.
        runtime.unsubscribe();
        let mut slices = slices.0.get().unwrap();

        let reason = "The PCB source no longer matches its saved digest.";
        slices.native_case_preview.set(NativeCasePreviewSlice {
            error: Some(reason.into()),
            ..Default::default()
        });
        assert!(publishes_text(&mut dom, reason));

        slices.native_case_preview.set(NativeCasePreviewSlice {
            snapshot: Some(PtrRc(preview.clone())),
            ..Default::default()
        });
        dom.render_immediate_to_vec();
        let find = |dom: &VirtualDom, name| component(dom, dom.base_scope().root_node(), name);
        let viewport = find(&dom, "CaseViewport").expect("the accepted preview mounts a viewport");
        assert!(viewport.0.is_some());
        assert!(find(&dom, "CaseCollisionChecks").is_none());

        runtime.set_native_model_delivery_test(
            &preview,
            ModelDeliveryRows {
                failures: vec![ModelFailure {
                    reference: "J1".into(),
                    reason: "Model unavailable".into(),
                }],
                ..Default::default()
            },
        );
        *slices.model_delivery_tick.write() += 1;
        assert!(publishes_text(&mut dom, "Board models: 0 of 1 decoded"));

        let scene = Rc::new(CadScene {
            scope,
            token: snapshot.token,
            snapshot,
            result: boardstudio_web_host::cad_jobs::CadResult {
                revision,
                ..Default::default()
            },
            prepared: PreparedCaseAssemblyIR {
                revision,
                bodies: vec![],
            },
            physical_fingerprint: None,
            mechanical: None,
            exact: true,
            contours: preview.contours.clone(),
        });
        runtime.set_cad_scene_test(Some(scene.clone()));
        slices.cad_scene.set(Some(PtrRc(scene)));
        dom.render_immediate_to_vec();
        assert!(find(&dom, "CaseCollisionChecks").is_some());
        assert_eq!(find(&dom, "CaseViewport"), Some(viewport));
    }
}
