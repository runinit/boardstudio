//! Single project-scoped electrical wiring solve shared by PCB, Keymap, Export, and Setup Guide.
use crate::runtime::Runtime;
use boardstudio_application::{AcceptedSnapshot, Lifecycle, Scope};
use boardstudio_web_ui_model::wiring::{PcbWiringResolution, WiringPlanIdentity};
use dioxus::prelude::*;
#[cfg(target_arch = "wasm32")]
use std::cell::Cell;
use std::rc::Rc;

/// One wiring solve shared by the PCB, Keymap and Export workspaces and the
/// Setup Guide. The signal lives at project scope so switching between
/// consumers or opening the guide never starts a second solve for the same
/// accepted plan.
#[derive(Clone, Copy)]
pub struct SharedPcbWiring {
    pub resolution_signal: Signal<PcbWiringResolution>,
    pub on_resolve: Callback<()>,
}

impl SharedPcbWiring {
    /// The resolution current for the runtime's accepted plan, or
    /// [`PcbWiringResolution::Idle`]. A disabled read never touches the
    /// signal, so callers that only sometimes need wiring stay unsubscribed
    /// while disabled. The shared hook itself never reads the signal in its
    /// render body; only consumers calling this method subscribe.
    pub fn current_resolution(&self, runtime: &Runtime, enabled: bool) -> PcbWiringResolution {
        if !enabled {
            return PcbWiringResolution::Idle;
        }
        let identity = current_input(runtime).map(|(identity, _, _)| identity);
        let visible = (self.resolution_signal)();
        match &visible {
            PcbWiringResolution::Current {
                identity: resolved, ..
            }
            | PcbWiringResolution::Failed {
                identity: resolved, ..
            } if Some(resolved) == identity.as_ref() => visible,
            _ => PcbWiringResolution::Idle,
        }
    }
}

pub fn use_pcb_wiring_shared(runtime: Rc<Runtime>, enabled: bool) -> SharedPcbWiring {
    let app = boardstudio_web_ui_model::store::use_app_store();
    let identity = enabled
        .then(|| {
            let _ = app.document.read();
            let _ = app.scope.read();
            let _ = app.snapshot_meta.read();
            current_input(&runtime)
        })
        .flatten()
        .map(|(identity, _, _)| identity);
    let mut resolution = use_signal(|| PcbWiringResolution::Idle);
    let resolve = use_callback({
        let runtime = runtime.clone();
        move |()| {
            if enabled {
                resolution.set(resolve_current_plan(&runtime));
            }
        }
    });
    #[cfg(target_arch = "wasm32")]
    let pending = use_hook(|| Rc::new(Cell::new(None::<dioxus::core::Task>)));
    #[cfg(target_arch = "wasm32")]
    use_drop({
        let pending = pending.clone();
        move || {
            if let Some(task) = pending.take() {
                task.cancel();
            }
        }
    });
    use_effect(use_reactive((&identity,), move |(identity,)| {
        #[cfg(target_arch = "wasm32")]
        if let Some(task) = pending.take() {
            task.cancel();
        }
        let Some(target) = identity else {
            return;
        };
        let already_current = matches!(
            &*resolution.peek(),
            PcbWiringResolution::Current { identity: resolved, .. } if resolved == &target
        );
        if already_current {
            return;
        }
        #[cfg(target_arch = "wasm32")]
        if matches!(&*resolution.peek(), PcbWiringResolution::Idle) {
            let runtime = runtime.clone();
            let pending_slot = pending.clone();
            pending.set(Some(spawn(async move {
                boardstudio_web_runtime::platform::yield_for_paint().await;
                pending_slot.take();
                if matches!(&*resolution.peek(), PcbWiringResolution::Idle)
                    && current_input(&runtime).is_some_and(|(identity, _, _)| identity == target)
                {
                    resolve.call(());
                }
            })));
            return;
        }
        resolve.call(());
    }));
    SharedPcbWiring {
        resolution_signal: resolution,
        on_resolve: resolve,
    }
}

fn resolve_current_plan(runtime: &Runtime) -> PcbWiringResolution {
    let Some((identity, accepted, scope)) = current_input(runtime) else {
        return PcbWiringResolution::Idle;
    };
    match runtime.resolve_electrical_preview(accepted, scope) {
        Ok(plan) => PcbWiringResolution::Current {
            identity,
            plan: Rc::new(plan),
        },
        Err(message) => PcbWiringResolution::Failed { identity, message },
    }
}

fn current_input(runtime: &Runtime) -> Option<(WiringPlanIdentity, AcceptedSnapshot, Scope)> {
    // The electrical preview is a board plan with React's instanceId=null. Normalize away a
    // physical-instance selection so Case/Layout instance changes don't churn the board query.
    // `with_board_only` keeps `scope_epoch` intact for `snapshot_current` validation.
    let scope = runtime.scope()?.with_board_only();
    let accepted = runtime.with_model(|model| {
        if matches!(
            model.lifecycle,
            Lifecycle::Empty | Lifecycle::Closing | Lifecycle::Closed
        ) || model.active_board_id != scope.board_id
        {
            return None;
        }
        model.accepted.clone()
    })?;
    if scope.session_epoch != accepted.session_epoch
        || scope.document_id != accepted.document.id
        || accepted.scene.revision != accepted.document.revision
        || !accepted
            .document
            .boards
            .iter()
            .any(|board| board.id == scope.board_id)
    {
        return None;
    }
    let identity = WiringPlanIdentity {
        scope: scope.clone(),
        token: accepted.token,
        revision: accepted.document.revision,
    };
    Some((identity, accepted, scope))
}
