//! Canvas lifetime and case controls consume immutable session snapshots.
use crate::runtime::{CadScene, Runtime};
use crate::shared_viewer::{CaseViewport, CaseViewportSource};
use crate::viewport_camera::current_exact_case;
use boardstudio_application::GenerationStatus;
use boardstudio_web_ui_model::use_app_store;
use boardstudio_web_ui_shared::ui::{
    alert::{Alert, AlertDescription, AlertVariant},
    button::{Button, ButtonVariant},
    checkbox::{Checkbox, CheckboxState},
    collapsible::{Collapsible, CollapsibleContent, CollapsibleTrigger},
    field::FieldLabel,
    toggle_group::{ToggleGroup, ToggleItem},
};
use boardstudio_web_ui_shared::viewport_3d::{
    AssemblyView, CameraViewPreset, RenderMode, Viewport3dControlBridge,
};
use dioxus::prelude::*;
use std::{collections::HashSet, rc::Rc};

use crate::case_generation_lifecycle::{
    AutomaticCaseGeneration, CaseGenerationOwner, CaseGeometryStatus, case_generation_title,
};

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

fn use_case_actions(generation_ready_override: Option<bool>) -> Option<CaseActions> {
    let runtime = use_context::<Rc<Runtime>>();
    let instance_selection = use_context::<crate::InstanceSelection>();
    let mechanical_settings =
        try_use_context::<crate::mechanical_settings::MechanicalSettingsSlot>()
            .map(|slot| slot.current());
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
    let generation_ready = generation_ready_override.unwrap_or_else(|| {
        mechanical_settings
            .as_ref()
            .is_some_and(|settings| settings.generation_ready)
    }) && snapshot_meta.is_some_and(|meta| {
        durability
            == boardstudio_application::Durability::Saved {
                revision: meta.revision,
            }
    });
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
    let mut cancel_live_preview = live_preview;
    let mut cancel_automatic = automatic_generation;
    let cancel = runtime.clone();
    let on_cancel = use_callback(move |()| {
        cancel_live_preview.set(false);
        cancel_automatic.write().set_enabled(false);
        cancel.cancel_generation();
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
    let exact_generation = matches!(
        generation_status,
        GenerationStatus::Ready { exact: true, .. }
    );
    let mechanical_export_ready = mechanical_export_configured
        && generation_ready
        && !generation_busy
        && export_outline_ready
        && exact_generation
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

/// Compact single-row Case generation, assembly display, camera preset, and
/// export controls for the stationary 42px stage toolbar. Shares [`CaseActions`]
/// with [`CasePanel`]; the automatic-generation effect stays solely in `CasePanel`.
#[component]
pub fn CaseToolbar() -> Element {
    let Some(actions) = use_case_actions(None) else {
        return rsx! {};
    };
    let bridge = try_use_context::<Viewport3dControlBridge>();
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
    let transient = bridge
        .as_ref()
        .and_then(Viewport3dControlBridge::transient_view);
    let camera_active = bridge
        .as_ref()
        .is_some_and(Viewport3dControlBridge::is_active);
    rsx! {
        div { class: "flex min-w-0 flex-1 flex-nowrap items-center gap-2", "data-workspace-toolbar": "case",
            if let (Some(bridge), Some(view)) = (bridge.clone(), transient) {
                if has_generated_bodies {
                    {
                        let bridge_assembly = bridge.clone();
                        let assembly_index = match view.assembly {
                            AssemblyView::Assembled => 0usize,
                            AssemblyView::Exploded => 1usize,
                            AssemblyView::Section => 2usize,
                        };
                        rsx! {
                            ToggleGroup {
                                aria_label: "Mechanical assembly view",
                                horizontal: true,
                                pressed: Some([assembly_index].into_iter().collect()),
                                on_pressed_change: move |next: HashSet<usize>| {
                                    let chosen = if next.contains(&1) {
                                        Some(AssemblyView::Exploded)
                                    } else if next.contains(&2) {
                                        Some(AssemblyView::Section)
                                    } else if next.contains(&0) {
                                        Some(AssemblyView::Assembled)
                                    } else {
                                        None
                                    };
                                    if let Some(assembly) = chosen {
                                        bridge_assembly.update_transient_view(|state| state.assembly = assembly);
                                    }
                                },
                                ToggleItem { index: 0usize, aria_label: "Assembled", class: "flex-none whitespace-nowrap px-2 text-xs [@media(pointer:coarse)]:min-h-11", "Assembled" }
                                ToggleItem { index: 1usize, aria_label: "Exploded", class: "flex-none whitespace-nowrap px-2 text-xs [@media(pointer:coarse)]:min-h-11", "Exploded" }
                                ToggleItem { index: 2usize, aria_label: "Section", class: "flex-none whitespace-nowrap px-2 text-xs [@media(pointer:coarse)]:min-h-11", "Section" }
                            }
                        }
                    }
                }
                {
                    let bridge_mode = bridge.clone();
                    let mode_index = match view.mode {
                        RenderMode::Shaded => 0usize,
                        RenderMode::Wireframe => 1usize,
                        RenderMode::Hybrid => 2usize,
                    };
                    rsx! {
                        ToggleGroup {
                            aria_label: "Display mode",
                            horizontal: true,
                            pressed: Some([mode_index].into_iter().collect()),
                            on_pressed_change: move |next: HashSet<usize>| {
                                let chosen = if next.contains(&0) {
                                    Some(RenderMode::Shaded)
                                } else if next.contains(&1) {
                                    Some(RenderMode::Wireframe)
                                } else if next.contains(&2) {
                                    Some(RenderMode::Hybrid)
                                } else {
                                    None
                                };
                                if let Some(mode) = chosen {
                                    bridge_mode.update_transient_view(|state| state.mode = mode);
                                }
                            },
                            ToggleItem { index: 0usize, aria_label: "Shaded", class: "flex-none whitespace-nowrap px-2 text-xs [@media(pointer:coarse)]:min-h-11", "Shaded" }
                            ToggleItem { index: 1usize, aria_label: "Wireframe", class: "flex-none whitespace-nowrap px-2 text-xs [@media(pointer:coarse)]:min-h-11", "Wireframe" }
                            ToggleItem { index: 2usize, aria_label: "Hybrid", class: "flex-none whitespace-nowrap px-2 text-xs [@media(pointer:coarse)]:min-h-11", "Hybrid" }
                        }
                    }
                }
                {
                    let bridge_hidden = bridge.clone();
                    rsx! {
                        ToggleGroup {
                            aria_label: "Hidden lines",
                            horizontal: true,
                            pressed: Some(if view.show_hidden { [0usize].into_iter().collect() } else { HashSet::new() }),
                            on_pressed_change: move |next: HashSet<usize>| {
                                let show_hidden = next.contains(&0);
                                bridge_hidden.update_transient_view(|state| state.show_hidden = show_hidden);
                            },
                            ToggleItem { index: 0usize, aria_label: "Show hidden lines", class: "flex-none whitespace-nowrap px-2 text-xs [@media(pointer:coarse)]:min-h-11", "Hidden" }
                        }
                    }
                }
                div { class: "flex flex-none flex-nowrap items-center gap-1", role: "group", "aria-label": "Assembly camera",
                    for (preset, short) in [
                        (CameraViewPreset::Isometric, "Iso"),
                        (CameraViewPreset::Top, "Top"),
                        (CameraViewPreset::Bottom, "Bottom"),
                    ] {
                        {
                            let bridge_cam = bridge.clone();
                            rsx! {
                                Button {
                                    key: "{preset.as_str()}",
                                    variant: ButtonVariant::Ghost,
                                    button_type: "button",
                                    aria_label: preset.label(),
                                    class: "flex-none whitespace-nowrap px-2 text-xs [@media(pointer:coarse)]:min-h-11",
                                    disabled: !camera_active,
                                    onclick: move |_| { let _ = bridge_cam.view(preset); },
                                    "{short}"
                                }
                            }
                        }
                    }
                }
            }
            FieldLabel { class: "mx-1.5 flex flex-none items-center gap-1.5 text-xs whitespace-nowrap text-muted-foreground [@media(pointer:coarse)]:min-h-11", html_for: live_preview_id.clone(),
                Checkbox {
                    id: live_preview_id.clone(),
                    aria_label: "Live preview",
                    checked: Some(checked),
                    on_checked_change: move |state: CheckboxState| on_toggle.call(state),
                }
                span { "Live preview" }
            }
            Button { variant: ButtonVariant::Secondary, button_type: "button",
                class: "flex-none whitespace-nowrap [@media(pointer:coarse)]:min-h-11",
                disabled: !actions.generation_ready || actions.generation_busy,
                onclick: move |_| on_generate.call(()), "Update preview" }
            Button { variant: ButtonVariant::Secondary, button_type: "button",
                class: "flex-none whitespace-nowrap [@media(pointer:coarse)]:min-h-11",
                disabled: !actions.generation_busy,
                onclick: move |_| on_cancel.call(()),
                "Cancel"
            }
            if actions.mechanical_export_configured {
                Button { variant: ButtonVariant::Secondary, button_type: "button",
                    class: "flex-none whitespace-nowrap [@media(pointer:coarse)]:min-h-11",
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
    let _model_delivery_tick = (store.previews.model_delivery_tick)();
    let actions = use_case_actions(generation_ready);
    crate::case_preview_lifecycle::use_native_case_preview(
        runtime.clone(),
        runtime.native_case_preview_key(),
    );
    let accepted_preview = runtime.native_case_preview();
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
    // The automatic-generation effect lives only here in `CasePanel` (never in
    // `CaseToolbar`), so the shared `CaseActions` signals never double-dispatch.
    let live_preview = actions.live_preview;
    let automatic_generation = actions.automatic_generation;
    let generation_owner = actions.generation_owner.clone();
    let generation_ready = actions.generation_ready;
    let has_reusable_result = actions.has_reusable_result;
    let generation_busy = actions.generation_busy;
    let current_scene = actions.current_scene.clone();
    let title = actions.title.clone();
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
                if generation.write().observe(
                    Some(owner.clone()),
                    generation_ready && live && accepted_is_current,
                    has_reusable_result,
                    generation_busy,
                ) {
                    runtime.start_generation(owner.scope);
                }
            }
        },
    ));
    let preview_only = current_scene.is_none();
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
                key: "{scope.session_epoch.0}:{scope.board_id}:{scope.instance_id:?}:{preview_only}",
                model_rows: model_rows.clone(),
                source,
            }
        }
    });
    rsx! {
        section { class: "relative flex h-full min-h-0 flex-1 flex-col gap-0 overflow-hidden bg-canvas p-0 [&_h2]:m-0 [&_p]:m-0", "aria-label": "Case assembly",
            p { class: "order-[9] m-0 flex-none px-3 py-1 text-xs leading-[1.35] text-muted-foreground", role: "status", "aria-live": "polite", "{title}" }
            if runtime.native_case_preview_pending() {
                p { class: "order-[9] m-0 flex-none px-3 py-1 text-xs leading-[1.35] text-muted-foreground", role: "status", "aria-live": "polite", "Preparing the accepted PCB preview…" }
            } else if runtime.native_case_preview_error().is_some() {
                p { class: "order-[9] m-0 flex-none px-3 py-1 text-xs leading-[1.35] text-destructive", role: "alert", "The accepted PCB preview could not be prepared." }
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
                div { class: "order-10 flex flex-none items-center border-t border-border bg-card px-3 py-1.5",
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

/// Case is strictly 3D-only: the dock never offers a `2D | 3D` switch, so the
/// view mode passed to the status summary is always `None` (with no handler).
pub(crate) fn case_dock_view_mode() -> Option<bool> {
    None
}

/// Case's stage layer identity, as `(id, data-stage-mode)`: always the 3D
/// layer. Case never renders a `#stage-2d` branch.
pub(crate) fn case_stage_layer_attrs() -> (&'static str, &'static str) {
    let attrs = boardstudio_web_ui_shared::canvas_surface::stage_layer_attrs(
        boardstudio_web_ui_shared::canvas_surface::StageMode::Mode3D,
    );
    (attrs.id, attrs.data_stage_mode)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn case_is_strictly_3d_only() {
        assert_eq!(case_dock_view_mode(), None);
        assert_eq!(case_stage_layer_attrs(), ("stage-3d", "3d"));
    }
}
