use super::auto_generation::exact_scene;
use crate::case_generation_lifecycle::{
    AutomaticCaseGeneration, CaseGenerationOwner, CaseGeometryStatus, case_generation_title,
};
use crate::runtime::{CadScene, MechanicalPackageScope, Runtime};
use boardstudio_application::{Durability, GenerationStatus};
use boardstudio_web_ui_model::mechanical_export::{
    MechanicalExportOptions, mechanical_export_options_if_cached,
};
use boardstudio_web_ui_model::use_app_store;
use boardstudio_web_ui_shared::inspector_primitives::{PanelSection, StatusBadgeTone, SummaryCard};
use boardstudio_web_ui_shared::ui::{
    button::{Button, ButtonVariant},
    checkbox::CheckboxState,
};
use dioxus::prelude::*;
use std::rc::Rc;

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
                class: "mt-2 justify-self-start",
                onclick: move |_| on_cancel.call(()),
                "Cancel generation"
            }
        }
    } else {
        rsx! {
            Button {
                variant: ButtonVariant::Secondary,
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
    pub(super) automatic_generation: Signal<AutomaticCaseGeneration>,
    pub(super) generation_owner: Option<CaseGenerationOwner>,
    pub(super) generation_ready: bool,
    pub(super) generation_busy: bool,
    pub(super) saved: bool,
    pub(super) generation_enabled: bool,
    pub(super) has_reusable_result: bool,
    pub(super) mechanical_exports: Option<MechanicalExportOptions>,
    pub(super) export_current: bool,
    pub(super) current_scene: Option<Rc<CadScene>>,
    pub(super) title: String,
    pub(super) on_generate: Callback<()>,
    pub(super) on_cancel: Callback<()>,
    pub(super) on_export: Callback<MechanicalPackageScope>,
    pub(super) on_toggle_live_preview: Callback<CheckboxState>,
}

impl CaseActions {
    pub(super) fn build_badge(&self) -> (String, StatusBadgeTone) {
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
    /// Reactive identity: data fields plus O(1) `Rc::ptr_eq` on
    /// `current_scene`. Signal handles and stable `use_callback` callbacks are
    /// intentionally excluded: `generation_enabled` already mirrors the live
    /// preview toggle and callbacks are recreated identically each render.
    fn eq(&self, other: &Self) -> bool {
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

pub(super) fn use_case_actions() -> Option<CaseActions> {
    use_context::<CaseActionsSlot>().current()
}
