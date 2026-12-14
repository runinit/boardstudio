//! Source projection: the accepted snapshot key, its mechanical resolution,
//! the projected [`Source`] and build admission.
use super::*;

/// The accepted snapshot and live scope while they describe the active
/// board/instance and a scene at the document revision.
pub(super) fn accepted_current(runtime: &Runtime) -> Option<(AcceptedSnapshot, Scope)> {
    // Read-only projection: clone only the accepted snapshot plus the active
    // board/instance ids, not the whole `ReadModel`.
    runtime.with_model(|model| {
        model
            .accepted
            .clone()
            .zip(runtime.scope())
            .filter(|(accepted, scope)| {
                scope.session_epoch == accepted.session_epoch
                    && scope.document_id == accepted.document.id
                    && scope.board_id == model.active_board_id
                    && scope.instance_id == model.active_instance_id
                    && accepted.scene.revision == accepted.document.revision
            })
    })
}

pub(super) fn use_projected_source(
    runtime: &Rc<Runtime>,
    store: boardstudio_web_ui_model::AppStore,
    key: &Option<SnapshotKey>,
) -> Option<Source> {
    use_memo(use_reactive((key,), {
        let runtime = runtime.clone();
        move |(key,)| project_source(&runtime, store, &key?)
    }))()
}

/// Whether the settled snapshot admits a Case build.
pub(super) fn use_admission_ready(
    runtime: &Rc<Runtime>,
    store: boardstudio_web_ui_model::AppStore,
    admission_key: &Option<SnapshotKey>,
    configured: bool,
) -> bool {
    use_memo(use_reactive((admission_key, &configured), {
        let runtime = runtime.clone();
        move |(key, configured)| {
            let Some(key) = key else {
                return false;
            };
            let Some(accepted) = key.accepted(&runtime) else {
                return false;
            };
            let resolved = store.resolved_document_or(&accepted);
            crate::case_generation_admission::is_ready_for_snapshot(
                &accepted, &resolved, &key.scope, configured,
            )
        }
    }))()
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct SnapshotKey {
    pub(super) scope: Scope,
    pub(super) token: SnapshotToken,
    pub(super) revision: u64,
}

impl SnapshotKey {
    fn accepted(&self, runtime: &Runtime) -> Option<AcceptedSnapshot> {
        // Read-only projection: clone only the accepted snapshot, not the
        // whole `ReadModel`.
        let accepted = runtime.with_model(|model| model.accepted.clone())?;
        (accepted.token == self.token && accepted.document.revision == self.revision)
            .then_some(accepted)
    }
}

fn project_source(
    runtime: &Runtime,
    store: boardstudio_web_ui_model::AppStore,
    key: &SnapshotKey,
) -> Option<Source> {
    let accepted = key.accepted(runtime)?;
    let captured = captured_case_inputs_cached(&accepted, &key.scope).ok()?;
    let effective = &captured.0;
    let resolved = store.resolved_document_or(&accepted);
    let configuration = effective.mechanical.clone().map(Rc::new);
    let instance_id = key.scope.instance_id.as_deref();
    let stored = &accepted.document;
    let mechanical_state = if let Some(id) = instance_id {
        let hardware = stored.hardware.as_ref()?;
        let instance = hardware
            .instances
            .iter()
            .find(|instance| instance.id == id)?;
        // Every half owns its configuration directly (ADR-0043): the legacy
        // shared overlay and its first-instance fallback are gone, so a stored
        // instance configuration alone marks the scope authored.
        if instance.mechanical.is_some() {
            MechanicalState::Authored
        } else if instance.mechanical_disabled || stored.mechanical_disabled {
            MechanicalState::Disabled
        } else {
            MechanicalState::Auto
        }
    } else if stored.mechanical.is_some() {
        MechanicalState::Authored
    } else if stored.mechanical_disabled {
        MechanicalState::Disabled
    } else {
        MechanicalState::Auto
    };
    let configuration = if instance_id.is_none() {
        stored
            .mechanical
            .as_ref()
            .filter(|config| config.board_id != key.scope.board_id)
            .map(|config| Rc::new(config.clone()))
            .or(configuration)
    } else {
        configuration
    };
    let outline_available = boardstudio_model::case_readiness::case_outline_available(
        &resolved,
        &accepted.scene,
        &key.scope.board_id,
    );
    let configuration =
        configuration.filter(|_| mechanical_state != MechanicalState::Auto || outline_available);
    let preview = (mechanical_state == MechanicalState::Disabled)
        .then(|| {
            default_configuration(stored, &key.scope.board_id)
                .ok()
                .map(Rc::new)
        })
        .flatten();
    let switch_access_mm = configuration.as_ref().map_or(0.0, |config| {
        use boardstudio_core_mechanical_base::mechanical::{datums, profiles};
        let Some(board) = effective.boards.iter().find(|b| b.id == config.board_id) else {
            return 0.0;
        };
        let ids: std::collections::HashSet<_> = board.part_ids.iter().collect();
        let definitions: std::collections::HashMap<_, _> =
            effective.definitions.iter().map(|d| (&d.id, d)).collect();
        effective
            .parts
            .iter()
            .filter(|part| ids.contains(&part.id))
            .filter_map(|part| {
                let definition = definitions.get(&part.definition_id)?;
                profiles::effective_family(config, part, definition)
            })
            .map(datums::sandwich_switch_access_above_plate_mm)
            .fold(0.0, f64::max)
    });
    Some(Source {
        switch_access_mm,
        part_mounting: configuration
            .as_ref()
            .map_or_else(Vec::new, |config| {
                part_mounting::part_mounting_rows(effective, &config.board_id, config)
            })
            .into(),
        auto_ports: configuration
            .as_ref()
            .map_or_else(Vec::new, |config| auto_port_rows(effective, config))
            .into(),
        mechanical_state,
        hole_loaded: false,
        preview,
        configuration,
    })
}

pub(super) struct AcceptedResolution {
    pub(super) settled: bool,
    pub(super) current: Option<Rc<MechanicalAssembly>>,
    pub(super) previous: Option<Rc<MechanicalAssembly>>,
}

#[cfg(all(test, not(target_arch = "wasm32")))]
thread_local! {
    pub(in crate::mechanical_settings) static SETTINGS_RESOLVES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn use_accepted_resolution(
    key: &Option<SnapshotKey>,
    runtime: &Rc<Runtime>,
    _workspace: Signal<Workspace>,
) -> AcceptedResolution {
    let runtime = runtime.clone();
    let resolution = use_memo(use_reactive((key,), move |(key,)| {
        let key = key?;
        let accepted = key.accepted(&runtime)?;
        #[cfg(test)]
        SETTINGS_RESOLVES.with(|count| count.set(count.get() + 1));
        runtime
            .resolve_accepted_mechanical_settings(accepted, key.scope)
            .ok()
            .map(|(assembly, _)| assembly)
    }))();
    AcceptedResolution {
        settled: true,
        current: resolution,
        previous: None,
    }
}

#[cfg(target_arch = "wasm32")]
pub(super) fn use_accepted_resolution(
    key: &Option<SnapshotKey>,
    runtime: &Rc<Runtime>,
    workspace: Signal<Workspace>,
) -> AcceptedResolution {
    let mut deferred = use_signal(|| None::<(SnapshotKey, Option<Rc<MechanicalAssembly>>)>);
    let previous = use_hook(|| {
        Rc::new(std::cell::RefCell::new(
            None::<(Scope, Rc<MechanicalAssembly>)>,
        ))
    });
    let warm = use_memo(use_reactive((key,), {
        let runtime = runtime.clone();
        move |(key,)| {
            let key = key?;
            let accepted = key.accepted(&runtime)?;
            try_resolved_mechanical_cached(&accepted, &key.scope).map(|(assembly, _)| assembly)
        }
    }))();
    let pending_key = key.as_ref().filter(|_| warm.is_none()).cloned();
    let task = use_hook(|| Rc::new(std::cell::Cell::new(None::<dioxus::core::Task>)));
    let runtime = runtime.clone();
    use_effect(use_reactive((&pending_key,), move |(pending_key,)| {
        if let Some(task) = task.take() {
            task.cancel();
        }
        let Some(key) = pending_key else {
            return;
        };
        let runtime = runtime.clone();
        task.set(Some(spawn(async move {
            boardstudio_web_runtime::platform::yield_for_paint().await;
            if *workspace.peek() != Workspace::Case || runtime.scope().as_ref() != Some(&key.scope)
            {
                return;
            }
            let Some(accepted) = key.accepted(&runtime) else {
                return;
            };
            let assembly = runtime
                .request_accepted_mechanical_settings(accepted, key.scope.clone())
                .await
                .ok();
            if *workspace.peek() == Workspace::Case
                && runtime.scope().as_ref() == Some(&key.scope)
                && key.accepted(&runtime).is_some()
            {
                deferred.set(Some((key, assembly)));
            }
        })));
    }));
    let Some(key) = key else {
        *previous.borrow_mut() = None;
        return AcceptedResolution {
            settled: false,
            current: None,
            previous: None,
        };
    };
    // A completed miss also unblocks legacy admission, which can have no assembly.
    let settled = warm.map(Some).or_else(|| {
        deferred
            .read()
            .as_ref()
            .filter(|(resolved, _)| resolved == key)
            .map(|(_, assembly)| assembly.clone())
    });
    let current = settled.clone().flatten();
    if let Some(assembly) = &current {
        *previous.borrow_mut() = Some((key.scope.clone(), assembly.clone()));
    }
    let mut previous = previous.borrow_mut();
    if previous
        .as_ref()
        .is_some_and(|(scope, _)| !scope.same_location(&key.scope))
    {
        previous.take();
    }
    AcceptedResolution {
        settled: settled.is_some(),
        current,
        previous: previous.as_ref().map(|(_, assembly)| assembly.clone()),
    }
}
