//! Canvas lifetime and case controls consume immutable session snapshots.
use crate::case_viewport::use_case_scenes;
use crate::mechanical_settings::{MechanicalSettingsSlot, MechanicalSettingsState};
use crate::runtime::{CadScene, MechanicalPackageScope, Runtime};
use crate::shared_viewer::{CaseViewport, CaseViewportSource};
use crate::viewport_camera::current_exact_case;
use boardstudio_application::{Durability, GenerationStatus, Lifecycle};
use boardstudio_model::model::{Finding, MechanicalAssembly, Severity};
use boardstudio_web_runtime::platform;
use boardstudio_web_ui_model::mechanical_export::{
    MechanicalExportOptions, mechanical_export_options_if_cached,
};
use boardstudio_web_ui_model::{ScopedOwner, store::PtrRc, use_app_store};
use boardstudio_web_ui_shared::inspector_primitives::{
    DisclosureCard, PanelSection, StatusBadge, StatusBadgeTone, SummaryCard,
};
use boardstudio_web_ui_shared::ui::{
    alert::{Alert, AlertDescription, AlertVariant},
    button::{Button, ButtonVariant},
    checkbox::{Checkbox, CheckboxState},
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
    AutomaticCaseGeneration, CaseGenerationOwner, CaseGeometryStatus, CaseSceneFidelity,
    case_generation_title,
};

fn case_build_card(
    section_title: &str,
    tabindex: Option<&'static str>,
    actions: &CaseActions,
    action: Element,
) -> Element {
    let (badge, badge_tone) = actions.build_badge();
    rsx! {
        PanelSection { title: section_title.to_owned(), tabindex: tabindex.map(str::to_owned),
            SummaryCard {
                title: "Case geometry".to_owned(),
                badge,
                badge_tone,
                subtitle: actions.title.clone(),
                class: "mb-0".to_owned(),
                {action}
            }
        }
    }
}

/// Compact `Case > Settings` build readiness summary card backed by the shared Case actions.
#[cfg(test)]
#[component]
pub(crate) fn CaseBuildReadinessCard() -> Element {
    let Some(actions) = use_case_actions() else {
        return rsx! {};
    };
    let on_generate = actions.on_generate;
    let on_cancel = actions.on_cancel;
    let action = if actions.generation_busy {
        rsx! {
            Button {
                variant: ButtonVariant::Secondary,
                button_type: "button",
                class: "mt-2 justify-self-start",
                onclick: move |_| on_cancel.call(()),
                "Cancel generation"
            }
        }
    } else {
        rsx! {
            Button {
                variant: ButtonVariant::Secondary,
                button_type: "button",
                class: "mt-2 justify-self-start",
                disabled: !actions.generation_ready,
                onclick: move |_| on_generate.call(()),
                if actions.has_reusable_result { "Regenerate geometry" } else { "Generate geometry" }
            }
        }
    };
    case_build_card("Build readiness", Some("-1"), &actions, action)
}

#[component]
pub(crate) fn CaseBuildOutputCard(on_open_settings: EventHandler<()>) -> Element {
    let Some(actions) = use_case_actions() else {
        return rsx! {};
    };
    case_build_card(
        "Build output",
        None,
        &actions,
        rsx! {
            Button {
                variant: ButtonVariant::Secondary,
                button_type: "button",
                class: "mt-2 justify-self-start",
                onclick: move |_| on_open_settings.call(()),
                "Open build controls"
            }
        },
    )
}

/// Shared Case generation/export action state (ADR-0016 export ownership).
///
/// Computed once in [`crate::workspace::CaseWorkspace`] (via
/// [`compute_case_actions`]) and fanned out through [`CaseActionsSlot`]
/// (`use_reactive_slot_eq`, NOT a static `use_context_provider` snapshot) so
/// the Live preview switch and `current_scene` swaps keep updating every
/// consumer. Children consume the slot through [`use_case_actions`].
/// [`use_case_toolbar_parts`] receives `&CaseActions` directly from the
/// workspace and never reads the slot (providers must not read their own
/// slot, or the version bump loops the render). The automatic-generation
/// effect lives only in `CasePanel`, so surfacing these controls in the
/// stationary toolbar never double-dispatches generation.
#[derive(Clone)]
pub(crate) struct CaseActions {
    automatic_generation: Signal<AutomaticCaseGeneration>,
    generation_owner: Option<CaseGenerationOwner>,
    generation_ready: bool,
    generation_busy: bool,
    saved: bool,
    generation_enabled: bool,
    has_reusable_result: bool,
    mechanical_exports: Option<MechanicalExportOptions>,
    export_current: bool,
    current_scene: Option<Rc<CadScene>>,
    title: String,
    on_generate: Callback<()>,
    on_cancel: Callback<()>,
    on_export: Callback<MechanicalPackageScope>,
    on_toggle_live_preview: Callback<CheckboxState>,
}

impl CaseActions {
    /// Reactive identity: data fields plus O(1) `Rc::ptr_eq` on
    /// `current_scene`. Signal handles and stable `use_callback` callbacks are
    /// intentionally excluded: `generation_enabled` already mirrors the live
    /// preview toggle and callbacks are recreated identically each render.
    fn reactive_eq(&self, other: &Self) -> bool {
        self.generation_owner == other.generation_owner
            && self.generation_ready == other.generation_ready
            && self.generation_busy == other.generation_busy
            && self.saved == other.saved
            && self.generation_enabled == other.generation_enabled
            && self.has_reusable_result == other.has_reusable_result
            && self.mechanical_exports == other.mechanical_exports
            && self.export_current == other.export_current
            && self.title == other.title
            && match (&self.current_scene, &other.current_scene) {
                (Some(a), Some(b)) => Rc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
    }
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

impl PartialEq for CaseActions {
    fn eq(&self, other: &Self) -> bool {
        self.reactive_eq(other)
    }
}

/// Reactive slot fanning the workspace-computed [`CaseActions`] out to
/// children. Version bumps only when [`CaseActions`] reactively differs, so
/// Live preview toggles and `current_scene` swaps propagate while identical
/// parent re-renders stay quiet.
#[derive(Clone)]
pub(crate) struct CaseActionsSlot(
    pub(crate) boardstudio_web_ui_model::state::ReactiveSlot<Option<CaseActions>>,
);

impl CaseActionsSlot {
    pub(crate) fn current(&self) -> Option<CaseActions> {
        self.0.current()
    }
}

pub(crate) fn compute_case_actions(generation_ready: bool) -> Option<CaseActions> {
    let runtime = use_context::<Rc<Runtime>>();
    let instance_selection = use_context::<crate::InstanceSelection>();
    let store = use_app_store();
    let case_generation = use_context::<crate::CaseGenerationState>();
    let automatic_generation = case_generation.automatic;

    drop(store.previews.cad_scene.read());
    let saved = use_memo(move || {
        (store.snapshot_meta)().is_some_and(|meta| {
            (store.durability)()
                == Durability::Saved {
                    revision: meta.revision,
                }
        })
    })();
    // Memoized so Preparing -> Running (and `AutomaticCaseGeneration` writes that
    // leave `enabled` unchanged) never re-render the whole Case workspace.
    let generation_status = store.generation;
    let generation_busy = use_memo(move || {
        matches!(
            generation_status(),
            GenerationStatus::Preparing { .. } | GenerationStatus::Running { .. }
        )
    })();
    let current_scope = (store.scope)();
    let snapshot_meta = (store.snapshot_meta)();
    let generation_ready = generation_ready && saved;
    // Read-only model projection without cloning the whole `ReadModel`.
    let snapshot = runtime.with_model(|model| model.accepted.clone());
    let generation_owner =
        snapshot
            .as_ref()
            .zip(current_scope.as_ref())
            .map(|(snapshot, scope)| CaseGenerationOwner {
                scope: scope.clone(),
                token: snapshot.token,
                revision: snapshot.document.revision,
            });
    let instance_current = crate::workspace::use_case_instance_current(store, instance_selection)();
    let quiet_model = use_memo(move || !(store.has_gesture)() && !(store.is_previewing)())();
    let generation_enabled = use_memo(move || automatic_generation.read().enabled())();

    // Guarded action callbacks close over render-time context only; every guard
    // re-validates live runtime state at click time (ADR-0016).
    let generate = runtime.clone();
    let generate_selection = instance_selection;
    let mut manual_generation = automatic_generation;
    let on_generate = use_callback(move |()| {
        let model = generate.model();
        if generate_selection.is_current(&model)
            && let Some(scope) = generate.scope()
            && let Some(snapshot) = model.accepted
        {
            let owner = CaseGenerationOwner {
                scope,
                token: snapshot.token,
                revision: snapshot.document.revision,
            };
            manual_generation.write().record_attempt(owner.clone());
            if !generate.start_generation(owner.scope.clone()) {
                manual_generation.write().clear_attempt(&owner);
            }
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
    let on_export = use_callback(move |package| {
        let model = export_mechanical.model();
        if let Some(owner) = export_owner.as_ref()
            && export_mechanical.scope().as_ref() == Some(&owner.scope)
            && export_instance_selection.is_current(&model)
            && model.accepted.as_ref().is_some_and(|accepted| {
                accepted.token == owner.token
                    && accepted.document.revision == owner.revision
                    && accepted.session_epoch == owner.scope.session_epoch
            })
        {
            export_mechanical.export_mechanical_package(package);
        }
    });
    let mut toggle_automatic = automatic_generation;
    let toggle_runtime = runtime.clone();
    let on_toggle_live_preview = use_callback(move |state: CheckboxState| {
        let enabled = bool::from(state);
        toggle_automatic.write().set_enabled(enabled);
        if !enabled && generation_busy {
            toggle_runtime.cancel_generation();
        }
    });

    let current_scene = runtime.cad_scene();
    let has_reusable_result = generation_owner
        .as_ref()
        .zip(current_scene.as_deref())
        .is_some_and(|(owner, scene)| exact_scene(owner, scene));
    let export_current = saved && instance_current && quiet_model;
    let stale = current_scene
        .as_ref()
        .zip(snapshot_meta)
        .is_some_and(|(scene, meta)| scene.token != meta.token);
    let title = use_memo(use_reactive(
        (&has_reusable_result, &stale, &current_scene.is_some()),
        move |(reusable, stale, has_scene)| {
            let geometry = if reusable {
                CaseGeometryStatus::CurrentExact
            } else if stale {
                CaseGeometryStatus::Previous
            } else if has_scene {
                CaseGeometryStatus::Preview
            } else {
                CaseGeometryStatus::Missing
            };
            case_generation_title(&generation_status(), geometry)
        },
    ))();
    let snapshot = snapshot.as_ref()?;
    // Read export options only from already-cached mechanical resolution so
    // first-frame renders never trigger a synchronous resolution on the UI
    // thread before `use_accepted_resolution` runs after paint.
    let mechanical_exports = current_scope
        .as_ref()
        .and_then(|scope| mechanical_export_options_if_cached(snapshot, scope));
    Some(CaseActions {
        automatic_generation,
        generation_owner,
        generation_ready,
        generation_busy,
        saved,
        generation_enabled,
        has_reusable_result,
        mechanical_exports,
        export_current,
        current_scene,
        title,
        on_generate,
        on_cancel,
        on_export,
        on_toggle_live_preview,
    })
}

fn use_case_actions() -> Option<CaseActions> {
    use_context::<CaseActionsSlot>().current()
}

/// Dedicated leaf component for the Case toolbar's Display shelf.
///
/// Isolates the `CaseTransientView` subscription from `CaseWorkspace` so
/// toggling assembly/display modes or dragging Section/Explode sliders never
/// re-renders `CaseWorkspace` or `MechanicalSettings`.
#[component]
fn CaseDisplayShelf(has_generated_bodies: bool) -> Element {
    use boardstudio_web_ui_shared::stage_toolbar::{stage_choice_shelf, stage_separator};
    let case_transient = try_use_context::<CaseTransientView>().map(|slot| slot.0);
    let display_state = use_memo(move || {
        case_transient.map(|transient| {
            let view = transient();
            (view.assembly, view.mode, view.show_hidden)
        })
    });
    let on_assembly = use_callback(move |assembly: AssemblyView| {
        if let Some(mut transient) = case_transient
            && transient.peek().assembly != assembly
        {
            transient.with_mut(|state| state.assembly = assembly);
        }
    });
    let on_mode = use_callback(move |mode: RenderMode| {
        if let Some(mut transient) = case_transient
            && transient.peek().mode != mode
        {
            transient.with_mut(|state| state.mode = mode);
        }
    });
    let (Some(mut transient), Some((assembly, mode, show_hidden))) =
        (case_transient, display_state())
    else {
        return rsx! {};
    };
    rsx! {
        if has_generated_bodies {
            {stage_choice_shelf(
                "Mechanical assembly view",
                Some(assembly),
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
            Some(mode),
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
            aria_pressed: show_hidden,
            onclick: move |_| transient.with_mut(|state| state.show_hidden = !state.show_hidden),
            "Hidden"
        }
    }
}

/// Unified trigger-row + second-row shelf toolbar for the Case workspace
/// (`Display > | Build > | Camera >`). Takes the workspace-computed
/// [`CaseActions`] by reference (single compute in `CaseWorkspace`); the
/// automatic-generation effect stays solely in `CasePanel`.
pub(crate) fn use_case_toolbar_parts(
    visible: bool,
    actions: Option<&CaseActions>,
    edit_groups: &[usize],
) -> boardstudio_web_ui_shared::stage_toolbar::StageToolbarParts {
    use boardstudio_web_ui_shared::stage_toolbar::{
        StageToolbarConfig, StageToolbarGroup, render_stage_toolbar, stage_separator,
        use_stage_toolbar_state,
    };
    let bridge = try_use_context::<Viewport3dControlBridge>();
    let edit_mode =
        try_use_context::<crate::workspace::CaseWorkspaceState>().map(|s| s.edit_mode());
    let toolbar_state = use_stage_toolbar_state(visible);
    let Some(actions) = actions else {
        return (rsx! {}, None, false);
    };
    let has_generated_bodies = actions
        .current_scene
        .as_ref()
        .is_some_and(|scene| scene.result.bodies.iter().any(|body| body.id != "pcb"));
    let active_group = toolbar_state.active();
    let shelf_content = match active_group {
        Some("display") => rsx! {
            CaseDisplayShelf { has_generated_bodies }
        },
        Some("build") => rsx! {
            CaseBuildControls { actions: actions.clone(), shelf: true }
            {stage_separator()}
            crate::case_collision::CaseCollisionChecks {}
        },
        Some("camera") => {
            if let Some(bridge) = bridge.clone() {
                let camera_active = bridge.is_active();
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
    let (badge, badge_tone) = actions.build_badge();
    let on_generate = actions.on_generate;
    let on_cancel = actions.on_cancel;
    let trailing = Some(rsx! {
        div { class: "ml-auto flex flex-none items-center gap-1.5",
            if let Some(mut edit_mode) = edit_mode
                && !edit_groups.is_empty()
            {
                div { class: "layout-toolbar-controls", role: "group", aria_label: "Edit mode",
                    for &group in edit_groups {
                        if let Some(label) = match group {
                            0 => Some("Edit gaskets"),
                            1 => Some("Edit mounts"),
                            2 => Some("Edit battery"),
                            _ => None,
                        } {
                            {
                                let bridge_edit = bridge.clone();
                                let active = edit_mode() == Some(group);
                                rsx! {
                                    button {
                                        key: "{group}",
                                        r#type: "button",
                                        class: "layout-toolbar-control",
                                        aria_label: label,
                                        aria_pressed: active,
                                        onclick: move |_| {
                                            let next = (edit_mode() != Some(group)).then_some(group);
                                            edit_mode.set(next);
                                            if next.is_some()
                                                && let Some(bridge) = &bridge_edit
                                            {
                                                let _ = bridge.view(CameraViewPreset::Top);
                                            }
                                        },
                                        "{label}"
                                    }
                                }
                            }
                        }
                    }
                }
                {stage_separator()}
            }
            div { class: "flex flex-none items-center gap-1.5", "aria-label": "Build readiness",
                StatusBadge { label: badge, tone: badge_tone }
                if actions.generation_busy {
                    button {
                        r#type: "button",
                        class: "layout-toolbar-control",
                        onclick: move |_| on_cancel.call(()),
                        "Cancel"
                    }
                } else {
                    button {
                        r#type: "button",
                        class: "layout-toolbar-control",
                        disabled: !actions.generation_ready,
                        onclick: move |_| on_generate.call(()),
                        if actions.has_reusable_result { "Regenerate" } else { "Generate" }
                    }
                }
            }
        }
    });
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
        trailing,
        shelf_content,
        visible,
    })
}

#[component]
fn MechanicalExportButtons(
    exports: MechanicalExportOptions,
    export_current: bool,
    on_export: Callback<MechanicalPackageScope>,
) -> Element {
    rsx! {
        for (scope, label) in [
            (MechanicalPackageScope::Jlc3dpStl, "JLC3DP STLs"),
            (MechanicalPackageScope::JlcCncStep, "JLCCNC STEPs"),
            (MechanicalPackageScope::Full, "Full package"),
        ] {
            {
                let readiness = exports.readiness(scope);
                let reason = readiness.reason(scope);
                rsx! {
                    span { key: "{label}", title: reason,
                        Button { variant: ButtonVariant::Ghost, class: "layout-toolbar-control",
                            disabled: !export_current || !readiness.ready(),
                            onclick: move |_| on_export.call(scope), "{label}" }
                        if let Some(reason) = reason.filter(|_| !readiness.ready() && !exports.needs_pcb_holes()) {
                            span { class: "sr-only", "{label}: {reason}" }
                        }
                    }
                }
            }
        }
        if exports.needs_pcb_holes() {
            crate::mechanical_settings::SavePcbMountingHoles {}
        }
    }
}

#[component]
fn CaseBuildControls(actions: CaseActions, #[props(default)] shelf: bool) -> Element {
    let live_preview_id = format!("case-live-preview-{}", dioxus::core::current_scope_id().0);
    let on_toggle = actions.on_toggle_live_preview;
    let on_generate = actions.on_generate;
    let on_cancel = actions.on_cancel;
    let checked = if actions.generation_enabled {
        CheckboxState::Checked
    } else {
        CheckboxState::Unchecked
    };
    let label_class = if shelf {
        "flex flex-none items-center gap-1.5 text-xs whitespace-nowrap text-muted-foreground [@media(pointer:coarse)]:min-h-11"
    } else {
        "mx-1.5 flex flex-none items-center gap-1.5 text-xs whitespace-nowrap text-muted-foreground [@media(pointer:coarse)]:min-h-11"
    };
    let toggle = rsx! {
        FieldLabel { class: label_class, html_for: live_preview_id.clone(),
            Checkbox {
                id: live_preview_id,
                aria_label: "Live preview",
                checked: Some(checked),
                on_checked_change: move |state: CheckboxState| on_toggle.call(state),
            }
            span { "Live preview" }
        }
    };
    rsx! {
        if shelf {
            div { class: "lane-custom", {toggle} }
            span { class: "layout-toolbar-sep", "aria-hidden": "true" }
        } else {
            {toggle}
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
        if let Some(exports) = actions.mechanical_exports {
            MechanicalExportButtons { exports, export_current: actions.export_current, on_export: actions.on_export }
        }
    }
}

/// Inline build strip shown only when the Setup Guide covers the main stage toolbar.
#[component]
pub fn CaseToolbar() -> Element {
    let Some(actions) = use_case_actions() else {
        return rsx! {};
    };
    rsx! {
        div { class: "flex min-w-0 flex-1 flex-nowrap items-center gap-2", "data-workspace-toolbar": "case",
            CaseBuildControls { actions }
        }
    }
}

#[component]
pub fn CasePanel(#[props(default)] show_inline_controls: bool) -> Element {
    let runtime = use_context::<Rc<Runtime>>();
    let store = use_app_store();
    let snapshot = use_memo(move || store.previews.native_case_preview.read().snapshot.clone())();
    let closed = use_memo(move || (store.lifecycle)() == Lifecycle::Closed);
    let preview_key = use_memo({
        let runtime = runtime.clone();
        move || {
            let _ = (store.scope)();
            let _ = (store.snapshot_meta)();
            (!closed())
                .then(|| runtime.native_case_preview_key())
                .flatten()
        }
    })();
    let actions = use_case_actions();
    crate::case_preview_lifecycle::use_native_case_preview(runtime.clone(), preview_key);
    use_effect(use_reactive((&snapshot,), {
        let runtime = runtime.clone();
        move |(snapshot,)| {
            // Only a new accepted preview snapshot starts delivery; unrelated
            // runtime changes must not re-enter the completed batch.
            // Yield past first paint in a component-scoped task before detaching
            // delivery so rapid tab switches past Case never launch `.step` fetches.
            if let Some(preview) = snapshot {
                let runtime = runtime.clone();
                spawn(async move {
                    platform::yield_for_paint().await;
                    #[cfg(target_arch = "wasm32")]
                    platform::sleep(120).await;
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
            actions: CasePanelBodyActions(actions),
            show_inline_controls,
        }
    }
}

/// Whether the automatic-generation task may skip its 120 ms post-paint
/// settle delay: only on fresh Case entry — no debounce (no prior exact
/// scene for this scope) and no Case canvas mounted yet — so exact CAD
/// generation starts immediately and can win the race to first upload
/// instead of landing as a post-paint draft-then-patch. A mounted canvas
/// (edit while already on Case) keeps the delay so exact delivery never
/// collides with initial paint (case-cold-generation Phase 6 precedent).
fn should_skip_paint_settle(has_prior_scene: bool, case_canvas_mounted: bool) -> bool {
    !has_prior_scene && !case_canvas_mounted
}

/// Yield past first paint, then give the canvas upload its own frame budget —
/// unless this is a fresh Case entry with no canvas mounted yet, in which
/// case exact CAD generation starts immediately so it can arrive before the
/// first upload instead of patching a draft after paint. The paint yield is
/// never skipped, so exact delivery never blocks initial shell paint.
async fn after_first_paint_exact_first(skip_settle: bool) {
    platform::yield_for_paint().await;
    #[cfg(target_arch = "wasm32")]
    if !skip_settle {
        platform::sleep(120).await;
    }
    #[cfg(not(target_arch = "wasm32"))]
    let _ = skip_settle;
}

/// Waits for the published Case preview's worker-built board meshes, if any are
/// still pending. Returns whether it waited.
async fn wait_for_pending_board_meshes(runtime: &Runtime) -> bool {
    let Some(preview) = runtime
        .native_case_preview()
        .filter(|preview| preview.pcb.board_meshes_pending())
    else {
        return false;
    };
    preview.pcb.wait_for_board_meshes().await;
    true
}

fn start_automatic_generation(
    runtime: &Rc<Runtime>,
    mut generation: Signal<AutomaticCaseGeneration>,
    owner: CaseGenerationOwner,
    sequence: u64,
) {
    if !generation.peek().is_pending(sequence) {
        return;
    }
    let (saved_owner, busy) = runtime.with_model(|model| {
        let saved_owner = model.durability
            == (Durability::Saved {
                revision: owner.revision,
            })
            && model.accepted.as_ref().is_some_and(|accepted| {
                accepted.token == owner.token && accepted.document.revision == owner.revision
            });
        let busy = matches!(
            model.generation,
            GenerationStatus::Preparing { .. } | GenerationStatus::Running { .. }
        );
        (saved_owner, busy)
    });
    let eligible = saved_owner && runtime.scope().as_ref() == Some(&owner.scope);
    let reusable = eligible
        && runtime
            .cad_scene()
            .is_some_and(|scene| exact_scene(&owner, &scene));
    if !generation
        .peek()
        .should_observe(Some(&owner), eligible, reusable, busy)
    {
        return;
    }
    if generation
        .write()
        .observe(Some(owner.clone()), eligible, reusable, busy)
    {
        let _span = boardstudio_web_runtime::perf::PerfSpan::new("bs:case_auto_gen");
        if !runtime.start_generation(owner.scope.clone()) {
            generation.write().clear_attempt(&owner);
        }
    }
}

/// Narrow props wrapper so `CasePanelBody` only re-renders when the fields it
/// actually reads change (ignoring `saved`, `generation_enabled`,
/// `mechanical_exports`, `export_current`, and `current_scene`).
#[derive(Clone)]
struct CasePanelBodyActions(CaseActions);

impl PartialEq for CasePanelBodyActions {
    fn eq(&self, other: &Self) -> bool {
        self.0.automatic_generation == other.0.automatic_generation
            && self.0.generation_owner == other.0.generation_owner
            && self.0.generation_ready == other.0.generation_ready
            && self.0.has_reusable_result == other.0.has_reusable_result
            && self.0.generation_busy == other.0.generation_busy
            && self.0.title == other.0.title
            && self.0.on_generate == other.0.on_generate
    }
}

#[derive(Default, PartialEq)]
struct CasePanelSettings {
    blocked_owner: Option<ScopedOwner>,
    assembly: Option<(ScopedOwner, PtrRc<MechanicalAssembly>)>,
    errors: Rc<[Finding]>,
}

#[cfg(test)]
thread_local! {
    static PANEL_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Mounted only while case actions resolve, so the automatic-generation effect
/// below (which lives in the panel, never in `CaseToolbar`, so the shared
/// `CaseActions` signals never double-dispatch) never runs conditionally.
#[component]
fn CasePanelBody(actions: CasePanelBodyActions, show_inline_controls: bool) -> Element {
    let _span = boardstudio_web_runtime::perf::PerfSpan::new("bs:case_panel_build");
    #[cfg(test)]
    PANEL_BUILDS.with(|count| count.set(count.get() + 1));
    let CaseActions {
        automatic_generation,
        generation_owner,
        generation_ready,
        has_reusable_result,
        generation_busy,
        title,
        on_generate,
        ..
    } = actions.0;
    let runtime = use_context::<Rc<Runtime>>();
    let store = use_app_store();
    let current_scene = use_memo({
        let runtime = runtime.clone();
        move || {
            // Rebind retained output when the accepted owner changes, even if
            // the preview signal still points at the same completed result.
            drop(store.previews.cad_scene.read());
            let _ = (store.scope)();
            let _ = (store.snapshot_meta)();
            runtime.cad_scene()
        }
    })();
    let preview = store.previews.native_case_preview.read().clone();
    let preview_pending = preview.pending;
    let model_rows = use_memo({
        let runtime = runtime.clone();
        move || {
            let snapshot = store.previews.native_case_preview.read().snapshot.clone()?;
            let _ = (store.previews.model_delivery_tick)();
            let _span = boardstudio_web_runtime::perf::PerfSpan::new("bs:case_model_delivery");
            runtime.native_model_delivery(&snapshot.0)
        }
    })();
    let accepted_preview = preview.snapshot.map(|snapshot| snapshot.0);
    // The single live-preview switch lives in `automatic_generation.enabled`;
    // reading the signal here subscribes this panel to toggle changes.
    let live_preview = use_memo(move || automatic_generation.read().enabled())();
    let has_prior_scene = generation_owner
        .as_ref()
        .zip(current_scene.as_deref())
        .is_some_and(|(owner, scene)| scene.is_exact() && scene.scope == owner.scope);
    let generation_status = store.generation;
    let generation_failed = use_memo(move || {
        matches!(
            generation_status(),
            GenerationStatus::Blocked { .. }
                | GenerationStatus::Failed { .. }
                | GenerationStatus::Cancelled { .. }
        )
    })();
    let settings_slot = try_use_context::<MechanicalSettingsSlot>();
    let settings = use_memo(move || {
        let Some(settings) = settings_slot.as_ref().map(MechanicalSettingsSlot::current) else {
            return CasePanelSettings::default();
        };
        CasePanelSettings {
            blocked_owner: blocked_settings_owner(&settings).cloned(),
            assembly: settings
                .identity()
                .zip(
                    settings
                        .scene
                        .as_ref()
                        .and_then(|scene| scene.assembly.as_ref()),
                )
                .map(|(owner, assembly)| (owner.clone(), PtrRc(assembly.clone()))),
            errors: settings.scene.as_ref().map_or_else(Rc::default, |scene| {
                scene
                    .findings
                    .iter()
                    .filter(|finding| finding.severity == Severity::Error)
                    .cloned()
                    .collect()
            }),
        }
    });
    let retry_preview = use_callback({
        let runtime = runtime.clone();
        move |()| {
            if let Some(key) = runtime.native_case_preview_key() {
                let runtime = runtime.clone();
                spawn(async move {
                    let _ = runtime.prepare_native_case_preview_for_key(key).await;
                });
            }
        }
    });
    use_effect(use_reactive(
        (
            &generation_ready,
            &generation_owner,
            &live_preview,
            &has_reusable_result,
            &generation_busy,
            &has_prior_scene,
            &preview_pending,
        ),
        {
            let runtime = runtime.clone();
            move |(
                generation_ready,
                owner,
                live,
                has_reusable_result,
                generation_busy,
                has_prior_scene,
                preview_pending,
            )| {
                let sequence = automatic_generation.peek().supersede_pending();
                let Some(owner) = owner else { return };
                let accepted_is_current = runtime.scope().as_ref() == Some(&owner.scope)
                    && runtime.with_model(|model| {
                        model.accepted.as_ref().is_some_and(|accepted| {
                            accepted.token == owner.token
                                && accepted.document.revision == owner.revision
                        })
                    });
                // While the board preview is prepared, the canvas has nothing to
                // upload, and a timer started now can land CAD mid canvas init as
                // a second scene submission. This effect re-runs once the preview
                // publishes or fails.
                if !automatic_generation.peek().enabled()
                    || !live
                    || !accepted_is_current
                    || generation_busy
                    || preview_pending
                {
                    return;
                }
                if !automatic_generation.peek().should_observe(
                    Some(&owner),
                    generation_ready,
                    has_reusable_result,
                    generation_busy,
                ) {
                    return;
                }
                let delay_ms = AutomaticCaseGeneration::debounce_delay_ms(has_prior_scene);
                // Read synchronously at effect time, before the viewport's async
                // mount path attaches its canvas: on fresh Case entry no canvas
                // is mounted yet, so the spawned task below may skip the settle
                // delay and start exact CAD immediately. A synchronously mounted
                // (warm-reuse) or already-mounted canvas keeps the delay.
                let skip_settle = should_skip_paint_settle(
                    has_prior_scene,
                    boardstudio_web_host::renderer_host::has_mounted_case_canvas(),
                );
                let runtime = runtime.clone();
                // Yield past first paint (plus any debounce) in a component-scoped
                // task cancelled on unmount so rapid tab switches past Case never
                // saturate `cad-worker`. Leaving Case unmounts this panel, which
                // cancels the task even mid-delay.
                spawn(async move {
                    if delay_ms == 0 {
                        after_first_paint_exact_first(skip_settle).await;
                    } else {
                        platform::sleep(delay_ms).await;
                    }
                    // A cold Case canvas holds its first upload until the worker
                    // finishes the board meshes. By the time those meshes land,
                    // the Case canvas is mounted, so always keep the post-paint
                    // settle delay here so exact CAD cannot collide with init.
                    if wait_for_pending_board_meshes(&runtime).await {
                        after_first_paint_exact_first(false).await;
                    }
                    start_automatic_generation(&runtime, automatic_generation, owner, sequence);
                });
            }
        },
    ));
    let scope = current_scene
        .as_ref()
        .map(|scene| &scene.scope)
        .or_else(|| {
            accepted_preview
                .as_ref()
                .map(|preview| &preview.owner.scope)
        })
        .cloned();
    let settings = settings.read();
    let allow_draft_over_stale = should_allow_draft_over_stale(
        generation_failed,
        generation_owner.as_ref(),
        settings.blocked_owner.as_ref(),
    );
    let mechanical = settings
        .assembly
        .as_ref()
        .map(|(owner, assembly)| (owner, &assembly.0));
    let (displayed_scene, exact_scene) = use_case_scenes(
        &runtime,
        scope.as_ref(),
        current_scene,
        live_preview,
        allow_draft_over_stale,
        mechanical,
    );
    let preview_mode = displayed_scene.as_ref().map_or("none", |scene| {
        if scene.fidelity == CaseSceneFidelity::Draft {
            "draft"
        } else if exact_scene.is_none() {
            "stale"
        } else if scene.is_fast_preview() {
            "fast-2.5d"
        } else {
            "exact"
        }
    });
    let viewport = scope.map(|scope| {
        let key = format!("{}:{}:{:?}", scope.session_epoch.0, scope.board_id, scope.instance_id);
        rsx! {
            CaseViewport {
                key: "{key}",
                model_rows: model_rows.clone(),
                source: CaseViewportSource { scope, displayed_scene, exact_scene, preview: accepted_preview.clone() },
            }
        }
    });
    // Transient banners float above the viewport's bottom-left, clear of the
    // bottom-right toolbar/objects panel and the top-right board-models popover,
    // so mounting them never resizes the flex-flow canvas container and never
    // trips the renderer's `ResizeObserver`. Both class strings stay literal so
    // Tailwind's content scan keeps them.
    let overlay_class = if show_inline_controls {
        "pointer-events-none absolute inset-x-3 bottom-20 z-[6] flex max-w-[min(70%,420px)] flex-col items-start gap-1.5"
    } else {
        "pointer-events-none absolute inset-x-3 bottom-9 z-[6] flex max-w-[min(70%,420px)] flex-col items-start gap-1.5"
    };
    let show_generation_retry = generation_failed && generation_ready && !generation_busy;
    let has_error_blockers = !generation_ready && !generation_failed && !settings.errors.is_empty();
    let show_transient_overlay =
        show_generation_retry || has_error_blockers || preview.pending || preview.error.is_some();
    rsx! {
        section { class: "relative flex h-full min-h-0 flex-1 flex-col gap-0 overflow-hidden bg-canvas p-0 [&_h2]:m-0 [&_p]:m-0", "aria-label": "Case assembly",
            p { class: "order-[9] m-0 h-7 flex-none truncate px-3 leading-7 text-xs text-muted-foreground", role: "status", "aria-live": "polite", "data-cad-preview-mode": preview_mode, title: "{title}", "{title}" }
            if show_transient_overlay {
                div { class: "{overlay_class}",
                    if show_generation_retry {
                        Button { variant: ButtonVariant::Secondary, class: "pointer-events-auto shadow-sm", onclick: move |_| on_generate.call(()), "Retry generation" }
                    }
                    if has_error_blockers {
                        for finding in settings.errors.iter() {
                            p { key: "{finding.id}", class: "pointer-events-auto m-0 rounded-md border border-border bg-card/95 px-2.5 py-1.5 text-xs text-destructive shadow-sm", role: "alert", "{finding.message}" }
                        }
                    }
                    if preview.pending {
                        p { class: "pointer-events-auto m-0 rounded-md border border-border bg-card/95 px-2.5 py-1.5 text-xs leading-[1.35] text-muted-foreground shadow-sm", role: "status", "aria-live": "polite", "Preparing the accepted PCB preview…" }
                    } else if let Some(error) = preview.error {
                        p { class: "pointer-events-auto m-0 rounded-md border border-border bg-card/95 px-2.5 py-1.5 text-xs leading-[1.35] text-destructive shadow-sm", role: "alert", "{error}" }
                        Button { variant: ButtonVariant::Secondary, class: "pointer-events-auto shadow-sm", onclick: move |_| retry_preview.call(()), "Retry PCB preview" }
                    }
                }
            }
            if let Some(preview) = accepted_preview.as_ref()
                && let Some(rows) = model_rows
                && (rows.delivered.len() != preview.pcb.preview().models.len() || !rows.failures.is_empty())
            {
                div { class: "absolute top-[46px] right-3 z-[6] max-w-[min(420px,calc(100%-24px))] max-[760px]:top-14 max-[760px]:right-2 max-[760px]:max-w-[calc(100%-16px)]",
                    DisclosureCard { title: format!("Board models: {} of {} decoded", rows.delivered.len(), preview.pcb.preview().models.len()),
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

fn should_allow_draft_over_stale(
    generation_failed: bool,
    generation_owner: Option<&CaseGenerationOwner>,
    blocked_owner: Option<&ScopedOwner>,
) -> bool {
    generation_failed
        || generation_owner
            .zip(blocked_owner)
            .is_some_and(|(owner, blocked)| {
                blocked.scope == owner.scope
                    && blocked.token == owner.token
                    && blocked.revision == owner.revision
            })
}

fn blocked_settings_owner(settings: &MechanicalSettingsState) -> Option<&ScopedOwner> {
    // Drop a retained same-scope scene only once mechanical resolution has
    // settled for the current owner and blocks generation. A transient `!saved`
    // window while persistence is in flight must keep holding the retained
    // scene rather than triggering a synchronous draft fallback.
    settings
        .identity()
        .filter(|_| settings.resolution_settled() && !settings.generation_ready)
}

fn exact_scene(owner: &CaseGenerationOwner, scene: &CadScene) -> bool {
    current_exact_case(
        owner,
        &scene.scope,
        scene.token,
        scene.snapshot.document.revision,
        scene.prepared.revision,
        scene.is_exact(),
    )
}

#[cfg(all(test, not(target_arch = "wasm32")))]
pub(crate) mod test_support {
    use dioxus::core::{
        AttributeValue, DynamicNode, Mutation, ScopeId, TemplateAttribute, TemplateNode, VNode,
        VirtualDom,
    };

    pub(crate) fn component(
        dom: &VirtualDom,
        node: &VNode,
        name: &str,
    ) -> Option<(Option<String>, ScopeId)> {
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

    pub(crate) fn publishes_text(dom: &mut VirtualDom, expected: &str) -> bool {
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

    pub(crate) fn attribute_values(edits: &[Mutation], name: &str) -> Vec<String> {
        edits
            .iter()
            .filter_map(|edit| match edit {
                Mutation::SetAttribute {
                    name: actual,
                    value: AttributeValue::Text(value),
                    ..
                } if actual == &name => Some(value.clone()),
                _ => None,
            })
            .collect()
    }

    pub(crate) fn element_attr(
        node: &VNode,
        attrs: &[TemplateAttribute],
        name: &str,
    ) -> Option<String> {
        attrs.iter().find_map(|attr| match attr {
            TemplateAttribute::Static {
                name: actual,
                value,
                ..
            } if *actual == name => Some((*value).to_owned()),
            TemplateAttribute::Dynamic { id } => {
                node.dynamic_attrs.get(*id)?.iter().find_map(|attr| {
                    (attr.name == name).then(|| match &attr.value {
                        AttributeValue::Text(value) => Some(value.clone()),
                        _ => None,
                    })?
                })
            }
            _ => None,
        })
    }

    pub(crate) fn visit_rendered_texts(
        dom: &VirtualDom,
        node: &VNode,
        roots: &[TemplateNode],
        visit: &mut impl FnMut(&str) -> bool,
    ) -> bool {
        for root in roots {
            match root {
                TemplateNode::Element { children, .. } => {
                    if visit_rendered_texts(dom, node, children, visit) {
                        return true;
                    }
                }
                TemplateNode::Text { text } => {
                    if visit(text) {
                        return true;
                    }
                }
                TemplateNode::Dynamic { id } => match &node.dynamic_nodes[*id] {
                    DynamicNode::Text(text) => {
                        if visit(&text.value) {
                            return true;
                        }
                    }
                    DynamicNode::Fragment(nodes) => {
                        for child in nodes {
                            if visit_rendered_texts(dom, child, child.template.roots, visit) {
                                return true;
                            }
                        }
                    }
                    DynamicNode::Component(child) => {
                        if let Some(scope) = child.mounted_scope(*id, node, dom) {
                            let root = scope.root_node();
                            if visit_rendered_texts(dom, root, root.template.roots, visit) {
                                return true;
                            }
                        }
                    }
                    DynamicNode::Placeholder(_) => {}
                },
            }
        }
        false
    }

    pub(crate) fn collect_texts(
        dom: &VirtualDom,
        node: &VNode,
        roots: &[TemplateNode],
        out: &mut Vec<String>,
    ) {
        visit_rendered_texts(dom, node, roots, &mut |text| {
            out.push(text.to_owned());
            false
        });
    }

    pub(crate) fn contains_rendered_text(dom: &VirtualDom, expected: &str) -> bool {
        let root = dom.base_scope().root_node();
        visit_rendered_texts(dom, root, root.template.roots, &mut |text| text == expected)
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::test_support::{collect_texts, component, element_attr, publishes_text};
    use super::*;
    use crate::case_preview::{
        NativePreviewSnapshot, accept_native_preview, capture_native_preview,
    };
    use crate::model_delivery::{ModelDeliveryRows, ModelFailure};
    use crate::selection::SelectionAdapter;
    use crate::{ResolvedAppearance, WorkspaceState, use_test_case_generation_state};
    use boardstudio_application::{AcceptedSnapshot, Scope};
    use boardstudio_model::model::{
        PcbModel, PcbPreview, Pose2, PreparedCaseAssemblyIR, Side, Vec2, Vec3,
    };
    use boardstudio_web_runtime::test_support::{TestDoc, new_native_runtime};
    use boardstudio_web_ui_model::{
        AppStore, Workspace,
        store::{NativeCasePreviewSlice, PreviewSlices, PtrRc, use_app_store_test_provider},
    };
    use dioxus::core::{DynamicNode, TemplateAttribute, TemplateNode, VirtualDom};
    use std::cell::Cell;

    fn use_panel_host_contexts() -> AppStore {
        let store = use_app_store_test_provider(use_context::<Rc<Runtime>>());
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
        store
    }

    fn use_test_case_actions(
        automatic_generation: Signal<AutomaticCaseGeneration>,
        generation_owner: Option<CaseGenerationOwner>,
        generation_ready: bool,
        generation_busy: bool,
    ) -> CaseActions {
        let on_generate = use_callback(|()| {});
        let on_cancel = use_callback(|()| {});
        let on_export = use_callback(|_| {});
        let on_toggle_live_preview = use_callback(|_| {});
        CaseActions {
            automatic_generation,
            generation_owner,
            generation_ready,
            generation_busy,
            saved: true,
            generation_enabled: false,
            has_reusable_result: false,
            mechanical_exports: None,
            export_current: false,
            current_scene: None,
            title: "Case".to_owned(),
            on_generate,
            on_cancel,
            on_export,
            on_toggle_live_preview,
        }
    }

    #[component]
    fn PreviewHost(slices: PtrRc<Cell<Option<PreviewSlices>>>) -> Element {
        slices.0.set(Some(use_panel_host_contexts().previews));
        let automatic_generation = use_signal(AutomaticCaseGeneration::new);
        let actions = use_test_case_actions(automatic_generation, None, false, false);
        rsx! {
            CasePanelBody {
                actions: CasePanelBodyActions(actions),
                show_inline_controls: false,
            }
        }
    }

    /// Markers for one template node's rendered children, flattening `if`/`for`
    /// fragments and naming components, so toggling the transient overlay can be
    /// compared against the flex-flow siblings around it.
    fn root_markers(node: &VNode, tpl: &TemplateNode) -> Vec<String> {
        match tpl {
            TemplateNode::Element { tag, attrs, .. } => vec![format!(
                "{tag}#{}",
                element_attr(node, attrs, "class").unwrap_or_default()
            )],
            TemplateNode::Text { text } => vec![format!("text:{text}")],
            TemplateNode::Dynamic { id } => match &node.dynamic_nodes[*id] {
                DynamicNode::Text(text) => vec![format!("text:{}", text.value)],
                DynamicNode::Placeholder(_) => vec![],
                DynamicNode::Component(child) => vec![format!(
                    "component:{}",
                    child.name.rsplit("::").next().unwrap_or(child.name)
                )],
                DynamicNode::Fragment(nodes) => nodes
                    .iter()
                    .flat_map(|node| {
                        node.template
                            .roots
                            .iter()
                            .flat_map(|root| root_markers(node, root))
                            .collect::<Vec<_>>()
                    })
                    .collect(),
            },
        }
    }

    fn find_in_vnode<T>(
        dom: &VirtualDom,
        node: &VNode,
        roots: &[TemplateNode],
        visit: &mut impl FnMut(&VNode, &str, &[TemplateAttribute], &[TemplateNode]) -> Option<T>,
    ) -> Option<T> {
        for root in roots {
            let found = match root {
                TemplateNode::Element {
                    tag,
                    attrs,
                    children,
                    ..
                } => visit(node, tag, attrs, children)
                    .or_else(|| find_in_vnode(dom, node, children, visit)),
                TemplateNode::Dynamic { id } => match &node.dynamic_nodes[*id] {
                    DynamicNode::Component(child) => {
                        child.mounted_scope(*id, node, dom).and_then(|scope| {
                            let root = scope.root_node();
                            find_in_vnode(dom, root, root.template.roots, visit)
                        })
                    }
                    DynamicNode::Fragment(nodes) => nodes
                        .iter()
                        .find_map(|child| find_in_vnode(dom, child, child.template.roots, visit)),
                    _ => None,
                },
                TemplateNode::Text { .. } => None,
            };
            if found.is_some() {
                return found;
            }
        }
        None
    }

    /// Markers for the direct children of `section[aria-label="Case assembly"]`.
    fn flow_markers(dom: &VirtualDom, node: &VNode) -> Option<Vec<String>> {
        find_in_vnode(
            dom,
            node,
            node.template.roots,
            &mut |n, tag, attrs, children| {
                (tag == "section"
                    && element_attr(n, attrs, "aria-label").as_deref() == Some("Case assembly"))
                .then(|| children.iter().flat_map(|c| root_markers(n, c)).collect())
            },
        )
    }

    /// Markers for the in-flow children only; the transient overlay is absolute.
    fn flex_flow_markers(markers: &[String]) -> Vec<&String> {
        markers
            .iter()
            .filter(|marker| !marker.contains("absolute"))
            .collect()
    }

    #[derive(Debug, PartialEq)]
    struct OverlayBanner {
        tag: String,
        role: Option<String>,
        live: Option<String>,
        texts: Vec<String>,
    }

    fn collect_banners(
        dom: &VirtualDom,
        node: &VNode,
        roots: &[TemplateNode],
        in_overlay: bool,
        out: &mut Vec<OverlayBanner>,
    ) {
        for root in roots {
            match root {
                TemplateNode::Element {
                    tag,
                    attrs,
                    children,
                    ..
                } => {
                    let overlay_here = in_overlay
                        || element_attr(node, attrs, "class")
                            .is_some_and(|class| class.contains("absolute inset-x-3"));
                    if overlay_here && (*tag == "p" || *tag == "button") {
                        let mut banner = OverlayBanner {
                            tag: (*tag).to_owned(),
                            role: element_attr(node, attrs, "role"),
                            live: element_attr(node, attrs, "aria-live"),
                            texts: Vec::new(),
                        };
                        collect_texts(dom, node, children, &mut banner.texts);
                        out.push(banner);
                    } else {
                        collect_banners(dom, node, children, overlay_here, out);
                    }
                }
                TemplateNode::Text { .. } => {}
                TemplateNode::Dynamic { id } => match &node.dynamic_nodes[*id] {
                    DynamicNode::Component(child) => {
                        if let Some(scope) = child.mounted_scope(*id, node, dom) {
                            let root = scope.root_node();
                            collect_banners(dom, root, root.template.roots, in_overlay, out);
                        }
                    }
                    DynamicNode::Fragment(nodes) => {
                        for node in nodes {
                            collect_banners(dom, node, node.template.roots, in_overlay, out);
                        }
                    }
                    _ => {}
                },
            }
        }
    }

    fn overlay_banners(dom: &VirtualDom, node: &VNode) -> Vec<OverlayBanner> {
        let mut out = Vec::new();
        collect_banners(dom, node, node.template.roots, false, &mut out);
        out
    }

    struct StatusLine {
        class: String,
        role: Option<String>,
        live: Option<String>,
        mode: Option<String>,
    }

    fn status_line(dom: &VirtualDom, node: &VNode) -> Option<StatusLine> {
        find_in_vnode(dom, node, node.template.roots, &mut |n, tag, attrs, _| {
            let class = element_attr(n, attrs, "class").unwrap_or_default();
            (tag == "p" && class.contains("order-[9]")).then(|| StatusLine {
                class,
                role: element_attr(n, attrs, "role"),
                live: element_attr(n, attrs, "aria-live"),
                mode: element_attr(n, attrs, "data-cad-preview-mode"),
            })
        })
    }

    struct MountedPreviewHost {
        runtime: Rc<Runtime>,
        dom: VirtualDom,
        slices: PreviewSlices,
        preview: Rc<NativePreviewSnapshot>,
        snapshot: AcceptedSnapshot,
        scope: Scope,
    }

    fn mount_preview_host(doc_id: &str, models: Vec<PcbModel>) -> MountedPreviewHost {
        let runtime = new_native_runtime();
        let document = TestDoc::new(doc_id)
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 20., y: 16. })
            .build();
        runtime.open_project(document).unwrap();
        let snapshot = runtime.model().accepted.unwrap();
        let scope = runtime.scope().unwrap();
        let preview = test_preview(&snapshot, &scope, models);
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
        let slices = slices.0.get().unwrap();
        MountedPreviewHost {
            runtime,
            dom,
            slices,
            preview,
            snapshot,
            scope,
        }
    }

    fn test_preview(
        snapshot: &AcceptedSnapshot,
        scope: &Scope,
        models: Vec<PcbModel>,
    ) -> Rc<NativePreviewSnapshot> {
        let capture = capture_native_preview(snapshot, scope, 1, "case-preview".into()).unwrap();
        let preview = PcbPreview {
            revision: snapshot.document.revision,
            thickness: 1.6,
            contours: capture.contours.clone(),
            surfaces: vec![],
            holes: vec![],
            models,
            diagnostics: vec![],
        };
        Rc::new(accept_native_preview(capture, preview).unwrap())
    }

    #[derive(Clone, Copy)]
    struct MountedCaseState {
        store: AppStore,
        automatic: Signal<AutomaticCaseGeneration>,
        selection: crate::shared_viewer::CaseSelection,
        selected_context: Signal<Option<boardstudio_web_ui_model::tree::ScopedTreeContext>>,
    }

    #[component]
    fn WorkspaceHost(state: PtrRc<Cell<Option<MountedCaseState>>>) -> Element {
        let mut store = use_panel_host_contexts();
        use_hook(move || store.workspace.set(Workspace::Case));
        let mut automatic = use_context::<crate::CaseGenerationState>().automatic;
        use_hook(move || automatic.write().set_enabled(false));
        use_context_provider(|| store.panels);
        let actions = boardstudio_web_ui_shared::workbench_actions::WorkbenchActions {
            select_tree: use_callback(|_| {}),
            navigate: use_callback(|_| {}),
            nudge_tree: use_callback(|_| {}),
            browse_parts: use_callback(|()| {}),
            select_module: use_callback(|_| {}),
        };
        use_context_provider(|| actions);
        state.0.set(Some(MountedCaseState {
            store,
            automatic,
            selection: use_context::<crate::workspace::CaseWorkspaceState>().selection(),
            selected_context: use_context::<SelectionAdapter>().selected_context,
        }));
        rsx! { crate::workspace::CaseWorkspace {} }
    }

    fn flush_case(dom: &mut VirtualDom) {
        for _ in 0..4 {
            dom.render_immediate_to_vec();
            let mut work = std::pin::pin!(dom.wait_for_work());
            let _ = std::future::Future::poll(
                work.as_mut(),
                &mut std::task::Context::from_waker(std::task::Waker::noop()),
            );
        }
        dom.render_immediate_to_vec();
    }

    fn mount_workspace(runtime: &Rc<Runtime>) -> (VirtualDom, MountedCaseState) {
        let state = PtrRc(Rc::new(Cell::new(None)));
        let mut dom = VirtualDom::new_with_props(
            WorkspaceHost,
            WorkspaceHostProps {
                state: state.clone(),
            },
        );
        dom.provide_root_context(runtime.clone());
        dom.rebuild_to_vec();
        (dom, state.0.get().unwrap())
    }

    fn preview_mode(dom: &VirtualDom) -> String {
        status_line(dom, dom.base_scope().root_node())
            .unwrap()
            .mode
            .unwrap()
    }

    fn exact_test_scene(snapshot: AcceptedSnapshot, scope: Scope) -> Rc<CadScene> {
        let revision = snapshot.document.revision;
        Rc::new(CadScene {
            scope,
            token: snapshot.token,
            snapshot,
            result: boardstudio_web_host::cad_jobs::CadResult {
                revision,
                ..Default::default()
            },
            prepared: Rc::new(PreparedCaseAssemblyIR {
                revision,
                bodies: vec![],
            }),
            physical_fingerprint: None,
            mechanical: None,
            fidelity: CaseSceneFidelity::Exact,
            contours: Rc::from([]),
        })
    }

    #[test]
    fn cold_case_builds_once_per_scene_and_ignores_unrelated_ticks() {
        use crate::case_viewport::SCENE_BUILDS;
        use crate::workspace::WORKSPACE_RENDERS;
        use boardstudio_web_ui_shared::panels::PanelSide;

        let runtime = new_native_runtime();
        let document = TestDoc::new("case-cold-churn")
            .board("board", &["sw1"])
            .rect_outline("board", Vec2::default(), Vec2 { x: 80., y: 60. })
            .switch_definition()
            .part("sw1", 20., 20.)
            .with(|doc| {
                doc.mechanical = Some(boardstudio_web_runtime::test_support::default_mech_config(
                    "board",
                ));
            })
            .build();
        runtime.open_project(document).unwrap();
        let scope = runtime.scope().unwrap();
        let snapshot = runtime.model().accepted.unwrap();
        let preview = test_preview(&snapshot, &scope, vec![]);
        let counts = || {
            (
                WORKSPACE_RENDERS.with(Cell::get),
                PANEL_BUILDS.with(Cell::get),
                SCENE_BUILDS.with(Cell::get),
            )
        };
        let start = counts();
        let (
            mut dom,
            MountedCaseState {
                mut store,
                mut automatic,
                selection,
                mut selected_context,
            },
        ) = mount_workspace(&runtime);

        store
            .previews
            .native_case_preview
            .set(NativeCasePreviewSlice {
                pending: true,
                ..Default::default()
            });
        flush_case(&mut dom);
        store
            .previews
            .native_case_preview
            .set(NativeCasePreviewSlice {
                snapshot: Some(PtrRc(preview)),
                ..Default::default()
            });
        flush_case(&mut dom);
        let find_viewport =
            |dom: &VirtualDom| component(dom, dom.base_scope().root_node(), "CaseViewport");
        let initial_viewport =
            find_viewport(&dom).expect("the accepted PCB preview mounts the viewport");
        let settled = counts();
        assert!(
            settled.0 - start.0 <= 3 && settled.1 - start.1 <= 3,
            "{start:?} -> {settled:?}"
        );
        assert_eq!(
            settled.2 - start.2,
            1,
            "pending and ready PCB status reuse the same empty CAD scene"
        );
        assert_eq!(preview_mode(&dom), "none");

        for panel in [Some(PanelSide::Objects), None, Some(PanelSide::Inspector)] {
            store.panels.active.set(panel);
            store.return_workspace.set(Workspace::Keycaps);
            *store.previews.model_delivery_tick.write() += 1;
            flush_case(&mut dom);
        }
        runtime
            .select_parts(
                vec!["sw1".into()],
                vec![],
                boardstudio_application::SelectionMode::Replace,
            )
            .unwrap();
        flush_case(&mut dom);
        assert_eq!(
            counts(),
            settled,
            "raw selection has no tree context and the other notifications change no Case content"
        );

        let context = runtime
            .with_model(|model| boardstudio_web_ui_model::tree::context_for_part(model, "sw1"))
            .unwrap();
        selected_context.set(Some(boardstudio_web_ui_model::tree::ScopedTreeContext {
            scope: scope.clone(),
            context,
        }));
        flush_case(&mut dom);
        assert!(
            find_in_vnode(
                &dom,
                dom.base_scope().root_node(),
                dom.base_scope().root_node().template.roots,
                &mut |n, _, attrs, _| (element_attr(n, attrs, "aria-label").as_deref()
                    == Some("Current selection"))
                .then_some(())
            )
            .is_some()
        );
        assert_eq!(counts().2, settled.2);

        // Exercise the display and selection consumers without changing the scene.
        let mut display = selection.display_value(&scope);
        display.set_color("pcb", "#123456");
        selection.save_display(&scope, display);
        selection.select_layer(scope.clone(), "pcb".into());
        assert!(publishes_text(&mut dom, "Part appearance"));
        let root = dom.base_scope().root_node();
        assert_eq!(
            find_in_vnode(&dom, root, root.template.roots, &mut |n, tag, attrs, _| {
                (tag == "input"
                    && element_attr(n, attrs, "aria-label").as_deref() == Some("Part colour"))
                .then(|| element_attr(n, attrs, "value"))
                .flatten()
            })
            .as_deref(),
            Some("#123456"),
        );
        assert_eq!(find_viewport(&dom), Some(initial_viewport.clone()));
        assert_eq!(counts().2, settled.2);

        automatic.write().set_enabled(true);
        // Render the real live-preview toggle before running its generation task.
        dom.render_immediate_to_vec();
        assert_eq!(preview_mode(&dom), "draft");
        assert_eq!(counts().2, settled.2 + 1);

        automatic.write().set_enabled(false);
        dom.render_immediate_to_vec();
        assert_eq!(preview_mode(&dom), "none");
        assert_eq!(find_viewport(&dom), Some(initial_viewport));
    }

    #[test]
    fn mounted_case_keeps_saving_geometry_and_reacts_to_terminal_generation() {
        use boardstudio_application::{JobId, Resolution};
        use boardstudio_model::{
            mechanical::change::{
                MechanicalChange, MechanicalDimension, MechanicalEdit, MechanicalTarget,
            },
            model::{EditCommand, EditOperation, EditPhase},
        };

        let runtime = new_native_runtime();
        let mut config = boardstudio_web_runtime::test_support::default_mech_config("board");
        config.closure_mounts = Some(vec![]);
        let document = TestDoc::new("case-scene-reactivity")
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 40., y: 30. })
            .with(|doc| doc.mechanical = Some(config))
            .build();
        boardstudio_web_runtime::test_support::block_on(
            boardstudio_web_runtime::test_support::project_name_test_support::open_document(
                &runtime, document,
            ),
        );
        let scope = runtime.scope().unwrap();
        let snapshot = runtime.model().accepted.unwrap();
        let (
            mut dom,
            MountedCaseState {
                mut store,
                mut automatic,
                ..
            },
        ) = mount_workspace(&runtime);

        runtime.set_cad_scene_test(Some(exact_test_scene(snapshot, scope.clone())));
        flush_case(&mut dom);
        assert_eq!(preview_mode(&dom), "exact");
        runtime
            .commit_with("Wall thickness", |snapshot| {
                Resolution::Submit(EditCommand {
                    base_revision: snapshot.document.revision,
                    transaction_id: "case-scene-wall".into(),
                    phase: EditPhase::Commit,
                    target_ids: vec![scope.board_id.clone()],
                    operation: EditOperation::ApplyMechanicalEdit {
                        edit: Box::new(MechanicalEdit {
                            target: MechanicalTarget::Board {
                                board_id: scope.board_id.clone(),
                            },
                            change: MechanicalChange::SetDimension {
                                field: MechanicalDimension::WallThickness,
                                value: 2.5,
                            },
                            mounting_hole: None,
                        }),
                    },
                })
            })
            .unwrap();
        assert!(matches!(
            runtime.model().durability,
            Durability::Saving { .. }
        ));
        automatic.write().set_enabled(true);
        // Render the accepted edit while persistence is still in flight.
        flush_case(&mut dom);
        assert_eq!(preview_mode(&dom), "stale");

        let job_id = JobId(1);
        for status in [
            GenerationStatus::Blocked {
                job_id,
                reason: "blocked geometry".into(),
            },
            GenerationStatus::Failed {
                job_id,
                reason: "failed generation".into(),
            },
            GenerationStatus::Cancelled { job_id },
        ] {
            store.generation.set(status);
            flush_case(&mut dom);
            assert_eq!(preview_mode(&dom), "draft");
            store.generation.set(GenerationStatus::Idle);
            flush_case(&mut dom);
            assert_eq!(preview_mode(&dom), "stale");
        }
        let snapshot = runtime.model().accepted.unwrap();
        runtime.set_cad_scene_test(Some(exact_test_scene(snapshot, scope)));
        flush_case(&mut dom);
        assert_eq!(preview_mode(&dom), "exact");
    }

    #[test]
    fn pending_preview_toggle_keeps_transient_status_in_the_absolute_overlay() {
        let MountedPreviewHost {
            mut dom,
            mut slices,
            preview,
            ..
        } = mount_preview_host("case-pending-overlay", vec![]);

        slices.native_case_preview.set(NativeCasePreviewSlice {
            snapshot: Some(PtrRc(preview.clone())),
            ..Default::default()
        });
        dom.render_immediate_to_vec();
        let find = |dom: &VirtualDom, name| component(dom, dom.base_scope().root_node(), name);
        let viewport = find(&dom, "CaseViewport").expect("the accepted preview mounts a viewport");
        let root = dom.base_scope().root_node();
        let baseline = flow_markers(&dom, root).expect("case assembly section");
        assert!(
            !baseline.iter().any(|marker| marker.contains("absolute")),
            "no overlay without transient banners: {baseline:?}"
        );
        assert_eq!(
            baseline
                .iter()
                .filter(|marker| marker.contains("order-[9]"))
                .count(),
            1,
            "only the persistent status line stays in flow: {baseline:?}"
        );
        let status = status_line(&dom, root).expect("persistent status line");
        assert!(
            status.class.contains("h-7"),
            "fixed single-line height: {}",
            status.class
        );
        assert_eq!(status.role.as_deref(), Some("status"));
        assert_eq!(status.live.as_deref(), Some("polite"));
        assert!(
            status.mode.is_some(),
            "data-cad-preview-mode hook is preserved"
        );
        assert!(overlay_banners(&dom, root).is_empty());

        // Toggling `pending` mounts the transient status inside the absolute
        // overlay; the flex-flow siblings and the viewport are untouched.
        slices.native_case_preview.set(NativeCasePreviewSlice {
            snapshot: Some(PtrRc(preview.clone())),
            pending: true,
            ..Default::default()
        });
        // The pending copy is static template text, so it never surfaces as a text
        // mutation; the overlay walker below asserts it instead.
        dom.render_immediate_to_vec();
        let root = dom.base_scope().root_node();
        assert_eq!(
            overlay_banners(&dom, root),
            vec![OverlayBanner {
                tag: "p".into(),
                role: Some("status".into()),
                live: Some("polite".into()),
                texts: vec!["Preparing the accepted PCB preview…".into()],
            }]
        );
        let toggled = flow_markers(&dom, root).expect("case assembly section");
        assert!(
            toggled
                .iter()
                .any(|marker| marker.contains("absolute inset-x-3")),
            "transient status mounts in the overlay container: {toggled:?}"
        );
        assert_eq!(flex_flow_markers(&baseline), flex_flow_markers(&toggled));
        assert_eq!(find(&dom, "CaseViewport"), Some(viewport.clone()));

        // Toggling back unmounts the overlay without touching the flex flow.
        slices.native_case_preview.set(NativeCasePreviewSlice {
            snapshot: Some(PtrRc(preview.clone())),
            ..Default::default()
        });
        dom.render_immediate_to_vec();
        let root = dom.base_scope().root_node();
        assert!(overlay_banners(&dom, root).is_empty());
        let restored = flow_markers(&dom, root).expect("case assembly section");
        assert_eq!(flex_flow_markers(&baseline), flex_flow_markers(&restored));
        assert_eq!(find(&dom, "CaseViewport"), Some(viewport.clone()));

        // Preview errors keep `role="alert"` and the retry action in the overlay.
        let reason = "The PCB source no longer matches its saved digest.";
        slices.native_case_preview.set(NativeCasePreviewSlice {
            snapshot: Some(PtrRc(preview)),
            error: Some(reason.into()),
            ..Default::default()
        });
        assert!(publishes_text(&mut dom, reason));
        let root = dom.base_scope().root_node();
        let banners = overlay_banners(&dom, root);
        assert!(
            banners.iter().any(|banner| {
                banner.tag == "p"
                    && banner.role.as_deref() == Some("alert")
                    && banner.texts.iter().any(|text| text == reason)
            }),
            "error keeps role=alert in the overlay: {banners:?}"
        );
        assert!(
            banners
                .iter()
                .any(|banner| banner.texts.iter().any(|text| text == "Retry PCB preview")),
            "error keeps its retry action in the overlay: {banners:?}"
        );
        let errored = flow_markers(&dom, root).expect("case assembly section");
        assert_eq!(flex_flow_markers(&baseline), flex_flow_markers(&errored));
        assert_eq!(find(&dom, "CaseViewport"), Some(viewport));
    }

    #[test]
    fn panel_updates_preview_delivery_and_scene_without_remounting_the_viewport() {
        use crate::case_viewport::{SCENE_BUILDS, STAGE_BUILDS};

        let MountedPreviewHost {
            runtime,
            mut dom,
            mut slices,
            preview,
            snapshot,
            scope,
        } = mount_preview_host(
            "case-preview",
            vec![PcbModel {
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
        );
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

        let rows = ModelDeliveryRows {
            failures: vec![ModelFailure {
                reference: "J1".into(),
                reason: "Model unavailable".into(),
            }],
            ..Default::default()
        };
        runtime.set_native_model_delivery_test(&preview, rows.clone());
        *slices.model_delivery_tick.write() += 1;
        assert!(publishes_text(&mut dom, "Board models: 0 of 1 decoded"));
        flush_case(&mut dom);
        let counts = || {
            (
                PANEL_BUILDS.with(Cell::get),
                STAGE_BUILDS.with(Cell::get),
                SCENE_BUILDS.with(Cell::get),
            )
        };
        let settled = counts();
        runtime.set_native_model_delivery_test(&preview, rows);
        *slices.model_delivery_tick.write() += 1;
        flush_case(&mut dom);
        assert_eq!(
            counts(),
            settled,
            "equivalent delivery rows reuse the panel, stage and scene"
        );

        let scene = exact_test_scene(snapshot, scope);
        runtime.set_cad_scene_test(Some(scene.clone()));
        slices.cad_scene.set(Some(PtrRc(scene)));
        dom.render_immediate_to_vec();
        assert_eq!(preview_mode(&dom), "exact");
        assert!(find(&dom, "CaseCollisionChecks").is_none());
        assert_eq!(find(&dom, "CaseViewport"), Some(viewport));
    }

    #[component]
    fn DisplayShelfHost(
        host_renders: PtrRc<Cell<usize>>,
        transient_cell: PtrRc<Cell<Option<Signal<TransientView>>>>,
    ) -> Element {
        host_renders.0.set(host_renders.0.get() + 1);
        let store = use_app_store_test_provider(use_context::<Rc<Runtime>>());
        let workspace = use_signal(|| Workspace::Case);
        use_context_provider(|| WorkspaceState(workspace));
        use_context_provider(|| store.instance_selection);
        use_test_case_generation_state();
        let transient = use_signal(TransientView::default);
        transient_cell.0.set(Some(transient));
        use_context_provider(|| CaseTransientView(transient));
        // Standalone host: no `CaseActionsSlot` provider, so the toolbar
        // falls back to a direct compute (no actions without a snapshot).
        let fallback = compute_case_actions(true);
        let (toolbar, shelf, _open) = use_case_toolbar_parts(true, fallback.as_ref(), &[]);
        rsx! {
            {toolbar}
            {shelf}
            CaseDisplayShelf { has_generated_bodies: true }
        }
    }

    #[test]
    fn display_shelf_leaf_isolates_case_transient_from_toolbar_host() {
        let runtime = new_native_runtime();
        let document = TestDoc::new("case-display-leaf")
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 20., y: 16. })
            .build();
        runtime.open_project(document).unwrap();

        let host_renders = PtrRc(Rc::new(Cell::new(0)));
        let transient_cell = PtrRc(Rc::new(Cell::new(None)));
        let mut dom = VirtualDom::new_with_props(
            DisplayShelfHost,
            DisplayShelfHostProps {
                host_renders: host_renders.clone(),
                transient_cell: transient_cell.clone(),
            },
        );
        dom.provide_root_context(runtime.clone());
        dom.rebuild_to_vec();
        let baseline_renders = host_renders.0.get();
        let mut transient = transient_cell
            .0
            .get()
            .expect("host provided CaseTransientView");

        // Slider drag changes neither CaseDisplayShelf nor its host.
        transient.with_mut(|view| {
            view.section_position = 0.35;
            view.explode_amount = 0.6;
        });
        let slider_edits = dom.render_immediate_to_vec().edits;
        assert_eq!(
            host_renders.0.get(),
            baseline_renders,
            "slider drag must not re-render toolbar host"
        );
        assert!(
            slider_edits.is_empty(),
            "slider drag must not even dirty CaseDisplayShelf DOM"
        );

        // Mode/assembly toggles update CaseDisplayShelf without re-rendering the host.
        transient.with_mut(|view| {
            view.assembly = AssemblyView::Section;
            view.mode = RenderMode::Wireframe;
            view.show_hidden = true;
        });
        let mode_edits = dom.render_immediate_to_vec().edits;
        assert_eq!(
            host_renders.0.get(),
            baseline_renders,
            "toggling Section/Wireframe/Hidden must not re-render toolbar host"
        );
        assert!(
            !mode_edits.is_empty(),
            "CaseDisplayShelf leaf should reflect mode/assembly updates"
        );
    }

    #[component]
    fn AutomaticGenerationObserver(
        automatic_generation: Signal<AutomaticCaseGeneration>,
        renders: PtrRc<Cell<usize>>,
    ) -> Element {
        let _enabled = automatic_generation.read().enabled();
        renders.0.set(renders.0.get() + 1);
        rsx! {}
    }

    #[component]
    fn ObserveGuardHost(
        busy_cell: PtrRc<Cell<Option<Signal<bool>>>>,
        observer_renders: PtrRc<Cell<usize>>,
    ) -> Element {
        use_panel_host_contexts();
        let runtime = use_context::<Rc<Runtime>>();
        let snapshot = runtime.model().accepted.unwrap();
        let scope = runtime.scope().unwrap();
        let owner = CaseGenerationOwner {
            scope,
            token: snapshot.token,
            revision: snapshot.document.revision,
        };
        // Live preview off: the automatic-generation effect must early-return
        // so toggling `busy` exercises only the no-op observe path.
        let automatic_generation = use_signal(|| {
            let mut generation = AutomaticCaseGeneration::new();
            generation.set_enabled(false);
            generation
        });
        let busy = use_signal(|| false);
        busy_cell.0.set(Some(busy));
        let actions = use_test_case_actions(automatic_generation, Some(owner), true, busy());
        rsx! {
            AutomaticGenerationObserver {
                automatic_generation,
                renders: observer_renders,
            }
            CasePanelBody {
                actions: CasePanelBodyActions(actions),
                show_inline_controls: false,
            }
        }
    }

    #[test]
    fn noop_automatic_generation_observe_does_not_dirty_subscribers() {
        let runtime = new_native_runtime();
        let document = TestDoc::new("case-auto-guard")
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 20., y: 16. })
            .build();
        runtime.open_project(document).unwrap();

        let busy_cell = PtrRc(Rc::new(Cell::new(None)));
        let observer_renders = PtrRc(Rc::new(Cell::new(0)));
        let mut dom = VirtualDom::new_with_props(
            ObserveGuardHost,
            ObserveGuardHostProps {
                busy_cell: busy_cell.clone(),
                observer_renders: observer_renders.clone(),
            },
        );
        dom.provide_root_context(runtime.clone());
        dom.rebuild_to_vec();
        assert_eq!(observer_renders.0.get(), 1);

        let mut busy = busy_cell.0.get().expect("host initialized busy signal");
        busy.set(true);
        dom.render_immediate_to_vec();
        dom.render_immediate_to_vec();
        busy.set(false);
        dom.render_immediate_to_vec();
        dom.render_immediate_to_vec();
        assert_eq!(
            observer_renders.0.get(),
            1,
            "no-op automatic_generation observations must not dirty subscribers"
        );
    }

    #[component]
    fn AutomaticGenerationHost(
        slices: PtrRc<Cell<Option<PreviewSlices>>>,
        owner: CaseGenerationOwner,
    ) -> Element {
        slices.0.set(Some(use_panel_host_contexts().previews));
        let automatic_generation = use_signal(AutomaticCaseGeneration::new);
        let actions = use_test_case_actions(automatic_generation, Some(owner), true, false);
        rsx! {
            CasePanelBody {
                actions: CasePanelBodyActions(actions),
                show_inline_controls: false,
            }
        }
    }

    #[test]
    fn automatic_generation_waits_for_the_pending_board_preview() {
        let runtime = new_native_runtime();
        let document = TestDoc::new("case-auto-waits-for-preview")
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 20., y: 16. })
            .build();
        runtime.open_project(document).unwrap();
        let snapshot = runtime.model().accepted.unwrap();
        let owner = CaseGenerationOwner {
            scope: runtime.scope().unwrap(),
            token: snapshot.token,
            revision: snapshot.document.revision,
        };
        let slices = PtrRc(Rc::new(Cell::new(None)));
        let mut dom = VirtualDom::new_with_props(
            AutomaticGenerationHost,
            AutomaticGenerationHostProps {
                slices: slices.clone(),
                owner,
            },
        );
        dom.provide_root_context(runtime.clone());
        dom.rebuild_to_vec();
        runtime.unsubscribe();
        let mut slices = slices.0.get().unwrap();
        // Run queued effects and spawned tasks, as the browser's event loop would.
        let run_tasks = |dom: &mut VirtualDom| {
            for _ in 0..4 {
                dom.render_immediate_to_vec();
                let mut work = std::pin::pin!(dom.wait_for_work());
                let _ = std::future::Future::poll(
                    work.as_mut(),
                    &mut std::task::Context::from_waker(std::task::Waker::noop()),
                );
            }
        };

        // While the board preview is prepared, CAD must not start, or the exact
        // scene lands mid canvas init as a second scene submission.
        slices.native_case_preview.set(NativeCasePreviewSlice {
            pending: true,
            ..Default::default()
        });
        run_tasks(&mut dom);
        assert_eq!(runtime.model().generation, GenerationStatus::Idle);

        // A published or failed preview settles the gate and generation starts.
        slices
            .native_case_preview
            .set(NativeCasePreviewSlice::default());
        run_tasks(&mut dom);
        assert_ne!(runtime.model().generation, GenerationStatus::Idle);
    }

    #[test]
    fn exact_first_skips_settle_only_on_fresh_unmounted_entry() {
        // Fresh Case entry with no canvas mounted yet: skip the settle delay
        // so exact CAD can win the race to first upload.
        assert!(should_skip_paint_settle(false, false));
        // A mounted canvas keeps the delay so exact delivery never collides
        // with initial paint (case-cold-generation Phase 6 precedent).
        assert!(!should_skip_paint_settle(false, true));
        // A prior exact scene always takes the debounce path, mounted or not.
        assert!(!should_skip_paint_settle(true, false));
        assert!(!should_skip_paint_settle(true, true));
        // The debounce branch and the skip branch are disjoint: a zero
        // debounce is exactly the no-prior-scene case the skip covers.
        assert_eq!(
            AutomaticCaseGeneration::debounce_delay_ms(false),
            0,
            "fresh entry must reach the exact-first branch"
        );
        assert_ne!(
            AutomaticCaseGeneration::debounce_delay_ms(true),
            0,
            "prior scene must keep the debounce branch"
        );
    }

    #[test]
    fn automatic_generation_with_prior_scene_keeps_the_debounce_branch() {
        use boardstudio_model::model::PreparedCaseAssemblyIR;

        let runtime = new_native_runtime();
        let document = TestDoc::new("case-auto-debounce-branch")
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 20., y: 16. })
            .build();
        runtime.open_project(document).unwrap();
        let snapshot = runtime.model().accepted.unwrap();
        let scope = runtime.scope().unwrap();
        let revision = snapshot.document.revision;
        let owner = CaseGenerationOwner {
            scope: scope.clone(),
            token: snapshot.token,
            revision,
        };
        // A retained exact scene for this scope routes the effect through the
        // debounce branch (`delay_ms != 0`), never the exact-first skip. Its
        // prepared IR is stale (previous revision), so the scene counts as a
        // prior scene without being reusable for the current owner.
        runtime.set_cad_scene_test(Some(Rc::new(CadScene {
            scope: scope.clone(),
            token: snapshot.token,
            snapshot,
            result: boardstudio_web_host::cad_jobs::CadResult {
                revision,
                ..Default::default()
            },
            prepared: Rc::new(PreparedCaseAssemblyIR {
                revision: revision + 1,
                bodies: vec![],
            }),
            physical_fingerprint: None,
            mechanical: None,
            fidelity: CaseSceneFidelity::Exact,
            contours: vec![].into(),
        })));
        let slices = PtrRc(Rc::new(Cell::new(None)));
        let mut dom = VirtualDom::new_with_props(
            AutomaticGenerationHost,
            AutomaticGenerationHostProps {
                slices: slices.clone(),
                owner,
            },
        );
        dom.provide_root_context(runtime.clone());
        dom.rebuild_to_vec();
        runtime.unsubscribe();
        let mut slices = slices.0.get().unwrap();
        // The debounce branch sleeps (a native self-waking yield) before the
        // mesh gate, so it needs more scheduler rounds than the skip branch.
        let run_tasks = |dom: &mut VirtualDom| {
            for _ in 0..10 {
                dom.render_immediate_to_vec();
                let mut work = std::pin::pin!(dom.wait_for_work());
                let _ = std::future::Future::poll(
                    work.as_mut(),
                    &mut std::task::Context::from_waker(std::task::Waker::noop()),
                );
            }
        };

        // While the board preview is prepared, CAD must not start on either branch.
        slices.native_case_preview.set(NativeCasePreviewSlice {
            pending: true,
            ..Default::default()
        });
        run_tasks(&mut dom);
        assert_eq!(runtime.model().generation, GenerationStatus::Idle);

        // Once the preview settles, the debounce branch still starts
        // generation (native `sleep` yields immediately; on wasm the 40 ms
        // debounce plus the kept settle delay protect initial paint).
        slices
            .native_case_preview
            .set(NativeCasePreviewSlice::default());
        run_tasks(&mut dom);
        assert_ne!(runtime.model().generation, GenerationStatus::Idle);
    }

    #[component]
    fn GenerationNarrowingHost(
        renders: PtrRc<Cell<usize>>,
        generation: PtrRc<Cell<Option<Signal<GenerationStatus>>>>,
    ) -> Element {
        renders.0.set(renders.0.get() + 1);
        let store = use_app_store_test_provider(use_context::<Rc<Runtime>>());
        use_context_provider(|| store.instance_selection);
        use_test_case_generation_state();
        generation.0.set(Some(store.generation));
        let _ = compute_case_actions(true);
        rsx! {}
    }

    #[test]
    fn generation_progress_rerenders_the_workspace_only_when_busy_flips() {
        use boardstudio_application::JobId;

        let runtime = new_native_runtime();
        let document = TestDoc::new("case-generation-narrowing")
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 20., y: 16. })
            .build();
        runtime.open_project(document).unwrap();
        let renders = PtrRc(Rc::new(Cell::new(0)));
        let generation = PtrRc(Rc::new(Cell::new(None)));
        let mut dom = VirtualDom::new_with_props(
            GenerationNarrowingHost,
            GenerationNarrowingHostProps {
                renders: renders.clone(),
                generation: generation.clone(),
            },
        );
        dom.provide_root_context(runtime);
        dom.rebuild_to_vec();
        let mut status = generation.0.get().expect("host exposed the store signal");
        let job_id = JobId(1);

        let idle = renders.0.get();
        status.set(GenerationStatus::Preparing { job_id });
        dom.render_immediate_to_vec();
        assert_eq!(renders.0.get(), idle + 1, "Idle -> Preparing flips busy");

        status.set(GenerationStatus::Running { job_id });
        dom.render_immediate_to_vec();
        assert_eq!(
            renders.0.get(),
            idle + 1,
            "Preparing -> Running keeps busy and must not re-render the workspace"
        );

        status.set(GenerationStatus::Ready {
            job_id,
            exact: true,
        });
        dom.render_immediate_to_vec();
        assert_eq!(renders.0.get(), idle + 2, "Running -> Ready clears busy");
    }

    type DebounceActions = (Signal<AutomaticCaseGeneration>, Callback<()>);

    #[component]
    fn DebounceActionsHost(actions: PtrRc<Cell<Option<DebounceActions>>>) -> Element {
        let store = use_app_store_test_provider(use_context::<Rc<Runtime>>());
        use_context_provider(|| store.instance_selection);
        use_test_case_generation_state();
        let case = compute_case_actions(true).unwrap();
        actions
            .0
            .set(Some((case.automatic_generation, case.on_generate)));
        rsx! {}
    }

    #[test]
    fn rapid_edits_dispatch_only_the_final_preview_and_manual_update_runs_immediately() {
        use boardstudio_application::Resolution;
        use boardstudio_model::{
            mechanical::change::{
                MechanicalChange, MechanicalDimension, MechanicalEdit, MechanicalTarget,
            },
            model::{EditCommand, EditOperation, EditPhase},
        };

        for manual in [false, true] {
            let runtime = new_native_runtime();
            let document = TestDoc::new("case-debounce")
                .board("board", &[])
                .rect_outline("board", Vec2::default(), Vec2 { x: 20., y: 16. })
                .build();
            runtime.open_project(document).unwrap();
            let scope = runtime.scope().unwrap();
            let actions = PtrRc(Rc::new(Cell::new(None)));
            let mut dom = VirtualDom::new_with_props(
                DebounceActionsHost,
                DebounceActionsHostProps {
                    actions: actions.clone(),
                },
            );
            dom.provide_root_context(runtime.clone());
            dom.rebuild_to_vec();
            let (automatic, manual_update) = actions.0.get().unwrap();
            let nudge = |value| {
                let accepted = runtime
                    .commit_with("Wall thickness", |snapshot| {
                        Resolution::Submit(EditCommand {
                            base_revision: snapshot.document.revision,
                            transaction_id: format!("wall-{value}"),
                            phase: EditPhase::Commit,
                            target_ids: vec![scope.board_id.clone()],
                            operation: EditOperation::ApplyMechanicalEdit {
                                edit: Box::new(MechanicalEdit {
                                    target: MechanicalTarget::Board {
                                        board_id: scope.board_id.clone(),
                                    },
                                    change: MechanicalChange::SetDimension {
                                        field: MechanicalDimension::WallThickness,
                                        value,
                                    },
                                    mounting_hole: None,
                                }),
                            },
                        })
                    })
                    .unwrap();
                CaseGenerationOwner {
                    scope: scope.clone(),
                    token: accepted.token,
                    revision: accepted.document.revision,
                }
            };
            dom.in_runtime(|| {
                let first = nudge(2.5);
                let first_timer = automatic.peek().supersede_pending();
                let latest = nudge(3.0);
                let obsolete_timer = automatic.peek().supersede_pending();
                let final_timer = automatic.peek().supersede_pending();
                start_automatic_generation(&runtime, automatic, first, first_timer);
                start_automatic_generation(&runtime, automatic, latest.clone(), obsolete_timer);
                assert_eq!(runtime.model().generation, GenerationStatus::Idle);
                if manual {
                    manual_update.call(());
                } else {
                    start_automatic_generation(&runtime, automatic, latest.clone(), final_timer);
                }
                let terminal = runtime.model().generation;
                assert!(matches!(terminal, GenerationStatus::Failed { .. }));
                start_automatic_generation(&runtime, automatic, latest, final_timer);
                assert_eq!(runtime.model().generation, terminal);
            });
        }
    }

    #[component]
    fn SavingStaleRetentionHost(
        settled_blocked: PtrRc<
            Cell<
                Option<(
                    bool,
                    CaseGenerationOwner,
                    crate::mechanical_settings::MechanicalSettingsState,
                )>,
            >,
        >,
    ) -> Element {
        let mut store = use_app_store_test_provider(use_context::<Rc<Runtime>>());
        use_hook(move || store.workspace.set(Workspace::Case));
        use_context_provider(|| store.instance_selection);
        let case_state = crate::workspace::use_case_workspace_state();
        let on_finding = use_callback(|_: String| {});
        let state = crate::mechanical_settings::use_mechanical_settings(case_state, on_finding);
        let runtime = use_context::<Rc<Runtime>>();
        let snapshot = runtime.model().accepted.unwrap();
        let scope = runtime.scope().unwrap();
        let owner = CaseGenerationOwner {
            scope,
            token: snapshot.token,
            revision: snapshot.document.revision,
        };
        let allow =
            should_allow_draft_over_stale(false, Some(&owner), blocked_settings_owner(&state));
        settled_blocked.0.set(Some((allow, owner, state)));
        rsx! {}
    }

    #[test]
    fn saving_edit_keeps_holding_retained_scene_while_blocked_edit_allows_draft() {
        use boardstudio_application::Resolution;
        use boardstudio_model::{
            mechanical::change::{
                MechanicalChange, MechanicalDimension, MechanicalEdit, MechanicalTarget,
            },
            model::{EditCommand, EditOperation, EditPhase},
        };

        let runtime = new_native_runtime();
        let mut config = boardstudio_web_runtime::test_support::default_mech_config("board");
        config.closure_mounts = Some(vec![]);
        let document = TestDoc::new("saving-stale-retention")
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 40., y: 30. })
            .with(|doc| {
                doc.mechanical = Some(config);
            })
            .build();
        boardstudio_web_runtime::test_support::block_on(
            boardstudio_web_runtime::test_support::project_name_test_support::open_document(
                &runtime, document,
            ),
        );

        let captured = PtrRc(Rc::new(Cell::new(None)));
        let mut dom = VirtualDom::new_with_props(
            SavingStaleRetentionHost,
            SavingStaleRetentionHostProps {
                settled_blocked: captured.clone(),
            },
        );
        dom.provide_root_context(runtime.clone());
        dom.rebuild_to_vec();

        let scope = runtime.scope().unwrap();
        runtime
            .commit_with("Wall thickness", |snapshot| {
                Resolution::Submit(EditCommand {
                    base_revision: snapshot.document.revision,
                    transaction_id: "wall-saving".into(),
                    phase: EditPhase::Commit,
                    target_ids: vec![scope.board_id.clone()],
                    operation: EditOperation::ApplyMechanicalEdit {
                        edit: Box::new(MechanicalEdit {
                            target: MechanicalTarget::Board {
                                board_id: scope.board_id.clone(),
                            },
                            change: MechanicalChange::SetDimension {
                                field: MechanicalDimension::WallThickness,
                                value: 2.5,
                            },
                            mounting_hole: None,
                        }),
                    },
                })
            })
            .unwrap();
        assert!(matches!(
            runtime.model().durability,
            Durability::Saving { .. }
        ));
        dom.render_immediate_to_vec();
        let (allow_while_saving, owner_saving, state_saving) = captured.0.take().unwrap();
        assert!(state_saving.resolution_settled());
        assert!(state_saving.generation_ready);
        assert!(
            !allow_while_saving,
            "in-flight persistence must keep holding retained same-scope scene instead of falling back to draft"
        );

        // Blocking state once settled for the current owner must allow draft fallback.
        let mut blocked_config =
            boardstudio_web_runtime::test_support::default_mech_config("board");
        blocked_config.closure_mounts = Some(vec![]);
        blocked_config.opening_allowance = Some(2.0);
        let blocked_doc = TestDoc::new("saving-stale-retention")
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 40., y: 30. })
            .with(|doc| {
                doc.mechanical = Some(blocked_config);
            })
            .build();
        boardstudio_web_runtime::test_support::block_on(
            boardstudio_web_runtime::test_support::project_name_test_support::open_document(
                &runtime,
                blocked_doc,
            ),
        );
        dom.render_immediate_to_vec();
        let (allow_when_blocked, owner_blocked, state_blocked) = captured.0.take().unwrap();
        assert!(state_blocked.resolution_settled());
        assert!(!state_blocked.generation_ready);
        assert!(allow_when_blocked);
        // Mismatched owner from the prior revision must not drop the new revision's retained scene.
        assert!(!should_allow_draft_over_stale(
            false,
            Some(&owner_saving),
            blocked_settings_owner(&state_blocked),
        ));
        assert!(should_allow_draft_over_stale(
            true,
            Some(&owner_blocked),
            blocked_settings_owner(&state_saving),
        ));
    }
}
