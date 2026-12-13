use super::{actions::use_case_actions, auto_generation::*, *};
use boardstudio_web_ui_shared::ui::popover::{Popover, PopoverContent, PopoverTrigger};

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

/// Narrow props wrapper so `CasePanelBody` only re-renders when the fields it
/// actually reads change (ignoring `saved`, `generation_enabled`,
/// `mechanical_exports`, `export_current`, and `current_scene`).
#[derive(Clone)]
pub(super) struct CasePanelBodyActions(pub(super) CaseActions);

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
    error_count: usize,
    warning_count: usize,
}

#[cfg(test)]
thread_local! {
    pub(super) static PANEL_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Mounted only while case actions resolve, so the automatic-generation effect
/// below (which lives in the panel, never in `CaseToolbar`, so the shared
/// `CaseActions` signals never double-dispatch) never runs conditionally.
#[component]
pub(super) fn CasePanelBody(actions: CasePanelBodyActions, show_inline_controls: bool) -> Element {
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
            error_count: settings.scene.as_ref().map_or(0, |scene| {
                scene
                    .findings
                    .iter()
                    .filter(|finding| finding.severity == Severity::Error)
                    .count()
            }),
            warning_count: settings.scene.as_ref().map_or(0, |scene| {
                scene
                    .findings
                    .iter()
                    .filter(|finding| finding.severity == Severity::Warning)
                    .count()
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
                    && runtime.with_model(|m| accepted_matches_owner(m.accepted.as_ref(), &owner));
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
    let current_scope = (store.scope)();
    let scope = resolve_case_panel_scope(
        current_scene.as_deref(),
        accepted_preview.as_deref(),
        current_scope.as_ref(),
    );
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
        if scene.fidelity == CaseSceneFidelity::FastPreview {
            "draft"
        } else if exact_scene.is_none() {
            "stale"
        } else if scene.has_cad_fast_preview_bodies() {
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
    let mechanical_warnings = settings.warning_count;
    // Ready to generate means resolution has no blocking error, so scene errors
    // alone stay hidden. Once warnings open the popover it lists every scene
    // finding, so the badge counts those errors too and never under-reports.
    let mechanical_errors = if generation_ready && mechanical_warnings == 0 {
        0
    } else {
        settings.error_count
    };
    let preview_error = preview.error.filter(|_| !preview.pending);
    let show_transient_overlay = show_generation_retry
        || mechanical_errors > 0
        || mechanical_warnings > 0
        || preview.pending
        || preview_error.is_some()
        || generation_busy;
    rsx! {
        section { class: "relative flex h-full min-h-0 flex-1 flex-col gap-0 overflow-hidden bg-canvas p-0 [&_h2]:m-0 [&_p]:m-0", "aria-label": "Case assembly",
            p { class: "sr-only", role: "status", "aria-live": "polite", "data-cad-preview-mode": preview_mode, "{title}" }
            if show_transient_overlay {
                div { class: "{overlay_class}",
                    if show_generation_retry {
                        Button { variant: ButtonVariant::Secondary, class: "pointer-events-auto shadow-sm", onclick: move |_| on_generate.call(()), "Retry generation" }
                    }
                    if mechanical_errors > 0 || mechanical_warnings > 0 || preview_error.is_some() {
                        CaseDiagnosticsPopover {
                            key: "{settings.blocked_owner.as_ref().map(|owner| owner.scope.scope_epoch).unwrap_or_default()}",
                            mechanical_errors, mechanical_warnings, preview_error, retry_preview,
                        }
                    }
                    if preview.pending {
                        p { class: "pointer-events-auto m-0 rounded-md border border-border bg-card/95 px-2.5 py-1.5 text-xs leading-[1.35] text-muted-foreground shadow-sm", role: "status", "aria-live": "polite", "Preparing the accepted PCB preview…" }
                    } else if generation_busy {
                        p { class: "rounded-md bg-card px-2.5 py-1.5 text-xs text-muted-foreground shadow-sm", aria_hidden: "true", "{title}" }
                    }
                }
            }
            if let Some(preview) = accepted_preview.as_ref()
                && let Some(rows) = model_rows
                && (rows.delivered.len() != preview.pcb.preview().models.len() || !rows.failures.is_empty())
            {
                div { class: "absolute top-[46px] right-3 z-[6] max-w-[min(420px,calc(100%-24px))] max-[760px]:top-14 max-[760px]:right-2 max-[760px]:max-w-[calc(100%-16px)]",
                    PanelAccordion { title: format!("Board models: {} of {} decoded", rows.delivered.len(), preview.pcb.preview().models.len()), default_open: false, lazy: true,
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

pub(super) fn resolve_case_panel_scope(
    current_scene: Option<&CadScene>,
    accepted_preview: Option<&crate::case_preview::NativePreviewSnapshot>,
    current_scope: Option<&Scope>,
) -> Option<Scope> {
    current_scene
        .map(|scene| &scene.scope)
        .or_else(|| {
            accepted_preview.map(|preview| {
                // Retained native previews carry the `scope_epoch` from when they were
                // prepared; prefer the live scope at the same location so tab round trips
                // before exact CAD completes never pass a stale `scope_epoch` into CaseViewport.
                current_scope
                    .filter(|scope| scope.same_location(&preview.owner.scope))
                    .unwrap_or(&preview.owner.scope)
            })
        })
        .cloned()
}

#[component]
fn CaseDiagnosticsPopover(
    mechanical_errors: usize,
    mechanical_warnings: usize,
    preview_error: Option<String>,
    retry_preview: EventHandler<()>,
) -> Element {
    use boardstudio_web_ui_shared::ui::icons::TriangleAlert;

    let mut open = use_signal(|| false);
    let heading_id =
        use_hook(|| format!("case-diagnostics-{}", dioxus::core::current_scope_id().0));
    let settings = try_use_context::<MechanicalSettingsSlot>();
    let show_finding = use_callback(move |id: String| {
        open.set(false);
        if let Some(settings) = &settings {
            settings.current().on_show_finding.call(id);
        }
    });
    let errors = mechanical_errors + usize::from(preview_error.is_some());
    let label = match (errors, mechanical_warnings) {
        (0, 1) => "1 warning".to_owned(),
        (0, warnings) => format!("{warnings} warnings"),
        (1, 0) => "1 error".to_owned(),
        (errors, 0) => format!("{errors} errors"),
        (1, 1) => "1 error · 1 warning".to_owned(),
        (1, warnings) => format!("1 error · {warnings} warnings"),
        (errors, 1) => format!("{errors} errors · 1 warning"),
        (errors, warnings) => format!("{errors} errors · {warnings} warnings"),
    };
    let trigger_class = if errors > 0 {
        "border border-border bg-card text-destructive shadow-sm [@media(pointer:coarse)]:min-h-control-touch"
    } else {
        "border border-border bg-card text-warning shadow-sm [@media(pointer:coarse)]:min-h-control-touch"
    };
    rsx! {
        Popover { class: "pointer-events-auto", is_modal: false, open: Some(open()),
            on_open_change: move |next| open.set(next),
            PopoverTrigger { class: "{trigger_class}",
                "data-case-diagnostics-trigger": "",
                TriangleAlert { class: "size-4" }
                span { aria_live: "polite", "{label}" }
            }
            PopoverContent { class: "case-diagnostics-popover", aria_labelledby: "{heading_id}",
                div { class: "mb-2 flex items-center justify-between gap-2",
                    h3 { id: "{heading_id}", class: "m-0 text-sm font-semibold", "Case diagnostics" }
                    Button { variant: ButtonVariant::Ghost, size: boardstudio_web_ui_shared::ui::button::ButtonSize::Sm,
                        onclick: move |_| open.set(false), "Close" }
                }
                if let Some(error) = preview_error {
                    p { class: "mb-2 text-sm text-destructive", role: "alert", "{error}" }
                    Button { variant: ButtonVariant::Secondary,
                        onclick: move |_| retry_preview.call(()), "Retry PCB preview" }
                }
                if mechanical_errors > 0 || mechanical_warnings > 0 {
                    crate::mechanical_settings::MechanicalDiagnosticsPopup { on_show_finding: show_finding }
                }
            }
        }
    }
}
