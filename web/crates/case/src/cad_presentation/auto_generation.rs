use crate::case_generation_lifecycle::{AutomaticCaseGeneration, CaseGenerationOwner};
use crate::mechanical_settings::MechanicalSettingsState;
use crate::runtime::{CadScene, Runtime};
use crate::viewport_camera::current_exact_case;
use boardstudio_application::{Durability, GenerationStatus};
use boardstudio_web_runtime::platform;
use boardstudio_web_ui_model::ScopedOwner;
use dioxus::prelude::*;
use std::rc::Rc;

/// Whether the automatic-generation task may skip its 120 ms post-paint
/// settle delay: only on fresh Case entry — no debounce (no prior exact
/// scene for this scope) and no Case canvas mounted yet — so exact CAD
/// generation starts immediately and can win the race to first upload
/// instead of landing as a post-paint draft-then-patch. A mounted canvas
/// (edit while already on Case) keeps the delay so exact delivery never
/// collides with initial paint (case-cold-generation Phase 6 precedent).
pub(super) fn should_skip_paint_settle(has_prior_scene: bool, case_canvas_mounted: bool) -> bool {
    !has_prior_scene && !case_canvas_mounted
}

/// Yield past first paint, then give the canvas upload its own frame budget —
/// unless this is a fresh Case entry with no canvas mounted yet, in which
/// case exact CAD generation starts immediately so it can arrive before the
/// first upload instead of patching a draft after paint. The paint yield is
/// never skipped, so exact delivery never blocks initial shell paint.
pub(super) async fn after_first_paint_exact_first(skip_settle: bool) {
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
pub(super) async fn wait_for_pending_board_meshes(runtime: &Runtime) -> bool {
    let Some(preview) = runtime
        .native_case_preview()
        .filter(|preview| preview.pcb.board_meshes_pending())
    else {
        return false;
    };
    preview.pcb.wait_for_board_meshes().await;
    true
}

pub(super) fn start_automatic_generation(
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

pub(super) fn should_allow_draft_over_stale(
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

pub(super) fn blocked_settings_owner(settings: &MechanicalSettingsState) -> Option<&ScopedOwner> {
    // Drop a retained same-scope scene only once mechanical resolution has
    // settled for the current owner and blocks generation. A transient `!saved`
    // window while persistence is in flight must keep holding the retained
    // scene rather than triggering a synchronous draft fallback.
    settings
        .identity()
        .filter(|_| settings.resolution_settled() && !settings.generation_ready)
}

pub(super) fn exact_scene(owner: &CaseGenerationOwner, scene: &CadScene) -> bool {
    current_exact_case(
        owner,
        &scene.scope,
        scene.token,
        scene.snapshot.document.revision,
        scene.prepared.revision,
        scene.is_exact(),
    )
}
