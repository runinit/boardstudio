//! Case mounting-hole review in PCB: preview what adopting the Case
//! assembly's mount requirements would change, Apply it through the same
//! reviewed scope, Undo exactly that adoption, and return to the Export row
//! the user came from.
use boardstudio_application::{Scope, SnapshotToken};
use boardstudio_core_mechanical_base::mechanical::clearance::{
    ClosureMountTransfer, PcbMountHoleStatus, PcbMountReview,
};
use boardstudio_web_runtime::runtime::PcbMountSyncOutcome;
use boardstudio_web_ui_model::handoffs::ExportReturnRow;
use boardstudio_web_ui_model::{Workspace, use_app_store};
use boardstudio_web_ui_shared::inspector_fields::TOUCH_CLS;
use boardstudio_web_ui_shared::inspector_primitives::{
    PanelAccordion, StatusBadgeTone, SummaryLine,
};
use boardstudio_web_ui_shared::ui::alert::{Alert, AlertVariant};
use boardstudio_web_ui_shared::ui::button::{Button, ButtonVariant};
use dioxus::prelude::*;
use std::rc::Rc;

/// Finding key an Export blocker shortcut focuses for this section.
pub const PCB_MOUNT_HOLES_FINDING: &str = "pcb:mounting-holes";

/// One reviewed mount preview: the scope and accepted identity Apply reuses.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MountPreview {
    pub scope: Scope,
    pub token: SnapshotToken,
    pub review: Rc<PcbMountReview>,
}

impl MountPreview {
    pub(crate) fn is_current(&self, scope: &Scope, token: SnapshotToken) -> bool {
        &self.scope == scope && self.token == token
    }
}

/// Project-wide slot shared by the inspector section and the 2D PCB overlay,
/// which render under different parents.
#[derive(Clone, Copy)]
pub(crate) struct MountPreviewSlot(pub Signal<Option<MountPreview>>);

pub(crate) fn use_mount_preview_slot() -> MountPreviewSlot {
    use_root_context(|| MountPreviewSlot(Signal::new_in_scope(None, ScopeId::ROOT)))
}

/// The last adoption this section committed, for its scoped Undo.
#[derive(Clone, Debug, PartialEq)]
struct Adoption {
    scope: Scope,
    token: SnapshotToken,
}

fn refresh(
    store: boardstudio_web_ui_model::AppStore,
    scope: &Scope,
) -> Result<MountPreview, String> {
    let (token, review) = store.runtime().pcb_mount_preview(scope)?;
    Ok(MountPreview {
        scope: scope.clone(),
        token,
        review: Rc::new(review),
    })
}

/// Live scope and token while the runtime is ready on this exact scope.
fn live_identity(
    store: boardstudio_web_ui_model::AppStore,
    scope: &Scope,
) -> Option<SnapshotToken> {
    let runtime = store.runtime();
    let snapshot = super::mode::ready_snapshot(&runtime)?;
    (runtime.scope().as_ref() == Some(scope)).then_some(snapshot.token)
}

#[component]
pub fn PcbMountHolesSection(
    scope: Scope,
    revision: u64,
    export_return: Option<ExportReturnRow>,
    on_export_return: Option<EventHandler<String>>,
) -> Element {
    let store = use_app_store();
    let MountPreviewSlot(mut slot) = use_mount_preview_slot();
    let mut feedback = use_signal(|| None::<Result<String, String>>);
    let mut adoption = use_signal(|| None::<Adoption>);
    let mut busy = use_signal(|| false);

    let token = live_identity(store, &scope);
    let preview = slot().filter(|preview| {
        preview.review.revision == revision
            && token.is_some_and(|token| preview.is_current(&scope, token))
    });
    let stale_preview = preview.is_none()
        && slot
            .peek()
            .as_ref()
            .is_some_and(|preview| preview.scope.same_location(&scope));
    let undo_target = adoption().filter(|item| item.scope == scope && Some(item.token) == token);
    // Return only for a PCB mounting-hole blocker on this board location; Export
    // revalidates that the row still exists when it takes focus.
    let return_row = export_return
        .as_ref()
        .filter(|row| row.blocker_key == PCB_MOUNT_HOLES_FINDING)
        .and_then(|row| {
            row.return_after_apply(Workspace::Pcb, &scope, [row.row_id.as_str()])
                .map(str::to_owned)
        });
    let from_export = export_return.as_ref().is_some_and(|row| {
        row.blocker_key == PCB_MOUNT_HOLES_FINDING
            && row.target_workspace() == Workspace::Pcb
            && row.scope.same_location(&scope)
    });

    let on_preview = {
        let scope = scope.clone();
        move |_| match refresh(store, &scope) {
            Ok(next) => {
                slot.set(Some(next));
                feedback.set(None);
            }
            Err(message) => feedback.set(Some(Err(message))),
        }
    };
    let on_apply = {
        let preview = preview.clone();
        move |_| {
            let Some(preview) = preview.clone() else {
                return;
            };
            if *busy.peek() {
                return;
            }
            busy.set(true);
            spawn(async move {
                let template =
                    boardstudio_web_catalogue::bundled::load_mounting_hole_definition().await;
                let result = template.and_then(|template| {
                    store.runtime().sync_pcb_mount_requirements(
                        preview.scope.clone(),
                        preview.token,
                        preview.review.revision,
                        (*template).clone(),
                    )
                });
                match result {
                    Ok(PcbMountSyncOutcome::Adopted(snapshot)) => {
                        adoption.set(Some(Adoption {
                            scope: preview.scope.clone(),
                            token: snapshot.token,
                        }));
                        feedback.set(Some(Ok("Case mounting holes applied to the PCB.".into())));
                        slot.set(refresh(store, &preview.scope).ok());
                    }
                    Ok(PcbMountSyncOutcome::AlreadySynced) => {
                        feedback.set(Some(
                            Ok("PCB mounting holes already match the Case.".into()),
                        ));
                    }
                    Err(message) => feedback.set(Some(Err(message))),
                }
                busy.set(false);
            });
        }
    };
    let on_undo = {
        let undo_target = undo_target.clone();
        move |_| {
            let Some(target) = undo_target.clone() else {
                return;
            };
            match store
                .runtime()
                .undo_pcb_mount_adoption(&target.scope, target.token)
            {
                Ok(_) => {
                    adoption.set(None);
                    feedback.set(Some(Ok("Mounting-hole adoption undone.".into())));
                    slot.set(refresh(store, &target.scope).ok());
                }
                Err(message) => feedback.set(Some(Err(message))),
            }
        }
    };

    let (badge, tone) = match &preview {
        None => ("Not reviewed".to_owned(), StatusBadgeTone::Neutral),
        Some(preview) if preview.review.needs_apply => {
            ("Needs apply".to_owned(), StatusBadgeTone::Warn)
        }
        Some(_) => ("In sync".to_owned(), StatusBadgeTone::Ready),
    };

    rsx! {
        PanelAccordion {
            title: "Case mounting holes".to_owned(),
            badge,
            badge_tone: tone,
            default_open: from_export,
            finding_key: PCB_MOUNT_HOLES_FINDING,
            if let Some(preview) = &preview {
                {review_summary(preview)}
            } else {
                p { class: "od-hint",
                    if stale_preview {
                        "The keyboard changed since the last preview. Preview again before applying."
                    } else {
                        "Preview the PCB holes the Case closures and supports need. Missing holes show dashed on the board."
                    }
                }
            }
            div { class: "flex flex-wrap gap-2",
                if preview.as_ref().is_some_and(|preview| preview.review.needs_apply) {
                    Button {
                        variant: ButtonVariant::Default,
                        button_type: "button",
                        class: TOUCH_CLS,
                        disabled: busy() || token.is_none(),
                        onclick: on_apply,
                        if busy() { "Applying…" } else { "Apply mounting holes" }
                    }
                }
                Button {
                    variant: ButtonVariant::Secondary,
                    button_type: "button",
                    class: TOUCH_CLS,
                    disabled: busy() || token.is_none(),
                    onclick: on_preview,
                    if preview.is_some() { "Refresh preview" } else { "Preview mounting holes" }
                }
                if undo_target.is_some() {
                    Button {
                        variant: ButtonVariant::Secondary,
                        button_type: "button",
                        class: TOUCH_CLS,
                        disabled: busy(),
                        onclick: on_undo,
                        "Undo apply"
                    }
                }
            }
            match feedback() {
                Some(Ok(message)) => rsx! { p { class: "od-hint", role: "status", "{message}" } },
                Some(Err(message)) => rsx! { Alert { variant: AlertVariant::Destructive, "{message}" } },
                None => rsx! {},
            }
            if let (Some(row_id), Some(on_return), true) = (return_row, on_export_return, adoption().is_some()) {
                Button {
                    variant: ButtonVariant::Outline,
                    button_type: "button",
                    class: "justify-self-start {TOUCH_CLS}",
                    onclick: move |_| on_return.call(row_id.clone()),
                    "Back to Export"
                }
            }
        }
    }
}

fn review_summary(preview: &MountPreview) -> Element {
    let review = &preview.review;
    let count = |status| {
        review
            .holes
            .iter()
            .filter(|hole| hole.status == status)
            .count()
    };
    let missing = count(PcbMountHoleStatus::Missing);
    let mismatched = count(PcbMountHoleStatus::DrillMismatch);
    let present = count(PcbMountHoleStatus::Present);
    let transferable = review
        .closures
        .iter()
        .filter(|closure| closure.transfer == ClosureMountTransfer::TransferablePcbMount)
        .count();
    let case_only: Vec<_> = review.case_only_closures().collect();
    rsx! {
        div { class: "grid gap-1",
            SummaryLine { label: "Holes in place".to_owned(), value: present.to_string() }
            if missing > 0 {
                SummaryLine { label: "Missing".to_owned(), value: missing.to_string() }
            }
            if mismatched > 0 {
                SummaryLine { label: "Drill changes".to_owned(), value: mismatched.to_string() }
            }
            if !review.stale.is_empty() {
                SummaryLine { label: "Stale holes removed".to_owned(), value: review.stale.len().to_string() }
            }
            SummaryLine { label: "Closures through PCB".to_owned(), value: transferable.to_string() }
            SummaryLine { label: "Case-only closures".to_owned(), value: case_only.len().to_string() }
        }
        if !case_only.is_empty() {
            p { class: "od-hint",
                "Case-only closures sit outside the PCB outline and fasten the Case shells only."
            }
            ul { class: "grid gap-0.5", aria_label: "Case-only closures",
                for closure in case_only {
                    li { key: "{closure.mount_id}", class: "od-hint",
                        "{closure.mount_id} · X {closure.at.x:.2} Y {closure.at.y:.2}"
                    }
                }
            }
        }
    }
}
