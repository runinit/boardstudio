//! Explicit collision checks share the accepted Case scene and model ownership.
use crate::{
    model_delivery::*,
    runtime::{CollisionCheckInput, CollisionCheckReport, Runtime},
};
use boardstudio_web_ui_model::use_app_store;
use boardstudio_web_ui_shared::inspector_fields::NumericField;
use boardstudio_web_ui_shared::inspector_primitives::PanelAccordion;
use boardstudio_web_ui_shared::ui::{
    alert::{Alert, AlertDescription, AlertVariant},
    callout::Callout,
    item::{Item, ItemSize},
};
use dioxus::prelude::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

#[derive(Clone, Default)]
struct CheckState {
    source: Option<CollisionCheckInput>,
    pending: bool,
    findings: Vec<CadCollisionPairFinding>,
    clearance_threshold_mm: f64,
    message: Option<String>,
    errors: Vec<String>,
    accuracy: Option<f64>,
}

impl CheckState {
    fn is_default(&self) -> bool {
        self.source.is_none()
            && !self.pending
            && self.findings.is_empty()
            && self.clearance_threshold_mm == 0.0
            && self.message.is_none()
            && self.errors.is_empty()
            && self.accuracy.is_none()
    }

    fn reset_if_dirty(mut state: Signal<CheckState>) {
        if !state.peek().is_default() {
            state.set(CheckState::default());
        }
    }
}

/// The toolbar owns the check even while Build's popover is closed.
pub(crate) fn use_case_collision_controls() -> Element {
    let runtime = use_context::<Rc<Runtime>>();
    let store = use_app_store();
    // Targeted subscriptions replacing the blanket runtime-version read. The
    // readiness check below stays a live runtime read.
    let scope = (store.scope)();
    let _snapshot_meta = (store.snapshot_meta)();
    drop(store.previews.cad_scene.read());
    let preview = store
        .previews
        .native_case_preview
        .read()
        .snapshot
        .as_ref()
        .map(|s| s.0.clone());
    let _model_delivery_tick = (store.previews.model_delivery_tick)();
    let input = runtime
        .cad_scene()
        .filter(|s| s.is_exact() && scope.as_ref().is_some_and(|scope| s.scope == *scope))
        .map(|scene| {
            let model_rows = preview
                .as_ref()
                .and_then(|p| runtime.native_model_delivery(p));
            CollisionCheckInput::new(scene, preview, model_rows)
        });
    let mut state = use_signal(CheckState::default);
    let mut clearance = use_signal(|| 0.0_f64);
    let sequence = use_hook(|| Rc::new(Cell::new(0_u64)));
    let alive = use_hook(|| Rc::new(Cell::new(true)));
    let latest = use_hook(|| Rc::new(RefCell::new(input.clone())));
    *latest.borrow_mut() = input.clone();
    use_effect(use_reactive((&input,), {
        let sequence = sequence.clone();
        let runtime = runtime.clone();
        move |_| {
            sequence.set(sequence.get().wrapping_add(1));
            runtime.cancel_collision_checks();
            // Guarded: a fresh mount is already default, so skip the write
            // that would schedule a spurious second render.
            CheckState::reset_if_dirty(state);
        }
    }));
    use_drop({
        let alive = alive.clone();
        let runtime = runtime.clone();
        move || {
            alive.set(false);
            runtime.cancel_collision_checks();
        }
    });
    let Some(input) = input else {
        return rsx! {};
    };
    let ready = runtime.collision_check_ready(&input);
    let threshold = Some(clearance());
    let mut start = {
        let runtime = runtime.clone();
        let input = input.clone();
        let sequence = sequence.clone();
        let alive = alive.clone();
        let latest = latest.clone();
        move |accuracy: Option<f64>| {
            let Some(threshold) = threshold else {
                return;
            };
            if !ready {
                return;
            }
            sequence.set(sequence.get().wrapping_add(1));
            let request = sequence.get();
            state.set(CheckState {
                source: Some(input.clone()),
                pending: true,
                accuracy,
                clearance_threshold_mm: threshold,
                ..Default::default()
            });
            let runtime = runtime.clone();
            let input = input.clone();
            let sequence = sequence.clone();
            let alive = alive.clone();
            let latest = latest.clone();
            spawn(async move {
                let current: Rc<dyn Fn() -> bool> = {
                    let alive = alive.clone();
                    let sequence = sequence.clone();
                    let latest = latest.clone();
                    let input = input.clone();
                    Rc::new(move || {
                        alive.get()
                            && sequence.get() == request
                            && latest.borrow().as_ref() == Some(&input)
                    })
                };
                let report: Option<CollisionCheckReport> = runtime
                    .check_collisions(input.clone(), threshold, accuracy, current.clone())
                    .await;
                if current() {
                    state.set(match report {
                        Some(report) => CheckState {
                            source: Some(input),
                            pending: false,
                            findings: report.findings,
                            errors: report.errors,
                            accuracy,
                            clearance_threshold_mm: threshold,
                            message: report.message,
                        },
                        None => CheckState::default(),
                    });
                }
            });
        }
    };
    let shown = state.read().clone();
    let shown = if shown.source.as_ref() == Some(&input) {
        shown
    } else {
        CheckState::default()
    };
    let mut check = start.clone();
    let clearance_change = {
        let sequence = sequence.clone();
        let runtime = runtime.clone();
        move |value: f64| {
            sequence.set(sequence.get().wrapping_add(1));
            runtime.cancel_collision_checks();
            clearance.set(value);
            CheckState::reset_if_dirty(state);
        }
    };
    rsx! {
        div { class: "relative flex flex-wrap items-center gap-2", "aria-label": "Collision check",
            div { class: "w-36",
                NumericField {
                    label: "Clearance (mm)", min: 0.0, step: 0.01, value: clearance(),
                    on_commit: clearance_change,
                }
            }
            button { r#type: "button", class: "layout-toolbar-control",
                disabled: !ready || threshold.is_none() || shown.pending,
                onclick: move |_| check(None), "Check collisions" }
            button { r#type: "button", class: "layout-toolbar-control",
                disabled: !ready || threshold.is_none() || shown.pending,
                onclick: move |_| start(Some(TIGHT_COLLISION_ACCURACY_MM)), "Check 0.01 mm" }
            if shown.pending {
                span { class: "text-xs text-muted-foreground", role: "status", "Checking…" }
                button { r#type: "button", class: "layout-toolbar-control",
                    onclick: move |_| {
                        sequence.set(sequence.get().wrapping_add(1)); runtime.cancel_collision_checks(); CheckState::reset_if_dirty(state);
                    }, "Cancel check" }
            }
            if !shown.errors.is_empty() || shown.message.is_some() || !shown.findings.is_empty() {
                PanelAccordion {
                    title: if !shown.findings.is_empty() {
                        format!("{} collision findings", shown.findings.len())
                    } else if !shown.errors.is_empty() {
                        "Collision check failed".to_owned()
                    } else {
                        "Collision check complete".to_owned()
                    },
                    default_open: true,
                    lazy: true,
                    div {
                        class: "grid max-h-[30vh] gap-1.5 overflow-y-auto",
                        "data-case-collision-findings": "",
                        if shown.accuracy.is_some() { Callout { "Requested accuracy: 0.01 mm. Unsupported accuracy remains uncertain." } }
                        for error in &shown.errors { Alert { variant: AlertVariant::Destructive, AlertDescription { "{error}" } } }
                        if let Some(message) = &shown.message { Callout { "{message}" } }
                        for (index, finding) in shown.findings.iter().enumerate() {
                            CollisionFindingView { key: "{index}", finding: finding.clone(), clearance_threshold_mm: shown.clearance_threshold_mm }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn CollisionFindingView(finding: CadCollisionPairFinding, clearance_threshold_mm: f64) -> Element {
    rsx! {
        Item { size: ItemSize::Sm, class: "items-start",
            p { "{finding.summary(clearance_threshold_mm)}" }
            PanelAccordion { title: "Witness identity".to_owned(), default_open: false, lazy: true,
                for identity in finding.provenance_details() { p { "{identity}" } }
                for detail in finding.qualification_details() { p { "{detail}" } }
            }
        }
    }
}
