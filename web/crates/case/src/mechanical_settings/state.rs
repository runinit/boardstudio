use super::*;

/// The accepted snapshot a request was rendered from; stale requests are refused.
/// The request scope with its snapshot token and revision, backed directly by
/// [`ScopedOwner`]. Snapshot-exact patches and reviewed document-scoped link
/// patches both dispatch via [`ScopedCommit::commit_or_report`].
#[derive(Clone, Debug, PartialEq)]
pub struct MechanicalSettingsRequest {
    pub identity: ScopedOwner,
    pub request_id: u64,
    pub field_id: String,
    pub edit: MechanicalSettingsEdit,
}

#[derive(Clone, Debug, PartialEq)]
pub enum MechanicalSettingsEdit {
    Change(MechanicalSettingsPatch),
    // Link/rejoin actions are admitted by their reviewed inputs across unrelated edits.
    Reviewed {
        change: MechanicalSettingsPatch,
        fingerprint: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MechanicalSettingsFeedbackState {
    Landed,
    Failed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MechanicalSettingsFeedback {
    pub request_id: u64,
    pub field_id: String,
    pub state: MechanicalSettingsFeedbackState,
    pub message: Option<String>,
}

/// One gasket support the shared viewer selects and the inspector resizes or unlinks.
#[derive(Clone, Debug, PartialEq)]
pub struct MechanicalGasketSupportRow {
    support: MechanicalGasketSupport,
    pub is_previous: bool,
}

impl std::ops::Deref for MechanicalGasketSupportRow {
    type Target = MechanicalGasketSupport;

    fn deref(&self) -> &Self::Target {
        &self.support
    }
}

impl MechanicalGasketSupportRow {
    pub fn saved_anchor(&self) -> MechanicalGasketAnchor {
        gasket_anchor(self)
    }
}

#[derive(Clone, PartialEq)]
pub(crate) struct MechanicalEditStatus {
    pub(crate) identity: ScopedOwner,
    pub(crate) editable: bool,
    pub(crate) disabled_reason: Option<String>,
    pub(crate) mismatch: Option<String>,
    pub(crate) transport: HardwareTransport,
    pub(crate) request_sequence: CopyValue<u64>,
    pub(crate) on_request: EventHandler<MechanicalSettingsRequest>,
}

/// Pointer-aware equality for shared allocations: `Rc::ptr_eq` short-circuits
/// the deep comparison so `use_reactive_slot_eq` stays O(1) while the same
/// resolved assembly/configuration flows through, with identical semantics
/// (deep equality) when the pointers differ.
fn ptr_eq_opt<T: PartialEq>(a: &Option<Rc<T>>, b: &Option<Rc<T>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Rc::ptr_eq(a, b) || a == b,
        (None, None) => true,
        _ => false,
    }
}

#[derive(Clone)]
pub(crate) struct MechanicalSceneData {
    pub(crate) layers: Rc<[MechanicalLayerRow]>,
    pub(crate) gasket_supports: Rc<[MechanicalGasketSupportRow]>,
    pub(crate) fit_parts: Rc<[MechanicalFitPart]>,
    pub(crate) fit_parts_resolved: bool,
    pub(crate) hardware_mounts: Rc<[MechanicalMountChoice]>,
    pub(crate) suggested_mounts: Rc<[Mount]>,
    pub(crate) suggested_suspension_mounts: Rc<[Mount]>,
    pub(crate) findings: Rc<[Finding]>,
    pub(crate) assembly: Option<Rc<MechanicalAssembly>>,
    pub(crate) quick_fixes: Rc<[DfmQuickFix]>,
}

impl PartialEq for MechanicalSceneData {
    fn eq(&self, other: &Self) -> bool {
        self.layers == other.layers
            && self.gasket_supports == other.gasket_supports
            && self.fit_parts == other.fit_parts
            && self.fit_parts_resolved == other.fit_parts_resolved
            && self.hardware_mounts == other.hardware_mounts
            && self.suggested_mounts == other.suggested_mounts
            && self.suggested_suspension_mounts == other.suggested_suspension_mounts
            && self.findings == other.findings
            && ptr_eq_opt(&self.assembly, &other.assembly)
            && self.quick_fixes == other.quick_fixes
    }
}

#[derive(Clone)]
pub(crate) struct MechanicalSettingsSlot(
    pub(crate) boardstudio_web_ui_model::state::ReactiveSlot<MechanicalSettingsState>,
);

impl MechanicalSettingsSlot {
    pub(crate) fn current(&self) -> MechanicalSettingsState {
        self.0.current()
    }
}

#[derive(Clone, PartialEq)]
pub struct MechanicalSettingsState {
    /// The Case preview may start generating: mechanical resolution has
    /// settled for the current snapshot (`resolution_settled`), admission
    /// allows a build, and the session is saved and idle. This is the
    /// can-start-generation flag — distinct from mere settings readiness
    /// (`resolution_settled`), which only says resolution finished and may
    /// still block generation via findings.
    pub generation_ready: bool,
    pub(crate) status: Option<MechanicalEditStatus>,
    pub(crate) source: Option<Source>,
    pub(crate) extract_profile: Option<MechanicalProfileExtractionPort>,
    pub(crate) scene: Option<MechanicalSceneData>,
    pub(crate) feedback: Signal<Rc<[MechanicalSettingsFeedback]>>,
    pub(super) hole_error: Option<String>,
    pub(super) retry_hole: EventHandler<()>,
    /// Mechanical resolution settled for the current snapshot (settings are
    /// ready). Necessary but not sufficient for [`Self::generation_ready`],
    /// which additionally requires admission, saved durability and idle
    /// generation. A transient `!saved` window must keep holding the
    /// retained same-scope scene rather than falling back to draft.
    pub(super) resolution_settled: bool,
    pub(super) hole: Option<Rc<PartDefinition>>,
    pub(crate) on_select_layer: EventHandler<String>,
    pub(crate) on_show_finding: EventHandler<String>,
}

impl MechanicalSettingsState {
    pub(crate) fn is_generated(&self) -> bool {
        self.status
            .as_ref()
            .is_some_and(|status| status.mismatch.is_none())
            && self
                .source
                .as_ref()
                .and_then(|source| source.configuration.as_ref())
                .is_some()
    }

    pub(crate) fn configuration(&self) -> Option<&MechanicalConfiguration> {
        self.source
            .as_ref()
            .and_then(|source| source.configuration.as_deref())
    }

    pub(crate) fn is_editable_for(&self, scope: &Scope, snapshot: &AcceptedSnapshot) -> bool {
        self.status.as_ref().is_some_and(|status| {
            status.editable
                && status
                    .identity
                    .is_current(Some(scope), Some(snapshot), None)
        })
    }

    pub(crate) fn identity(&self) -> Option<&ScopedOwner> {
        self.status.as_ref().map(|status| &status.identity)
    }

    pub(crate) fn resolution_settled(&self) -> bool {
        self.resolution_settled
    }

    pub(crate) fn submit_patch(&self, patch: MechanicalSettingsPatch) -> bool {
        let Some(status) = self.status.as_ref() else {
            return false;
        };
        status.editable
            && submit_settings_request(
                &status.identity,
                status.request_sequence,
                status.on_request,
                patch.field_id(),
                MechanicalSettingsEdit::Change(patch),
            )
    }
}

#[derive(Clone, Debug, PartialEq)]
struct SnapshotKey {
    scope: Scope,
    token: SnapshotToken,
    revision: u64,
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

#[derive(Clone, Copy, PartialEq)]
pub(super) enum MechanicalState {
    Auto,
    Authored,
    Disabled,
}

/// Everything projected from the accepted document for one scope, token and revision.
/// `configuration`/`preview` compare by allocation identity first so the settings
/// slot stays O(1) across ticks that reuse the same resolved configuration.
#[derive(Clone)]
pub(crate) struct Source {
    pub(super) configuration: Option<Rc<MechanicalConfiguration>>,
    pub(super) preview: Option<Rc<MechanicalConfiguration>>,
    pub(super) mechanical_state: MechanicalState,
    pub(super) auto_ports: Rc<[AutoPortRow]>,
    pub(super) hole_loaded: bool,
    pub(super) part_mounting: Rc<[part_mounting::PartMountingRow]>,
    pub(super) pair_counterpart: Option<String>,
}

impl PartialEq for Source {
    fn eq(&self, other: &Self) -> bool {
        ptr_eq_opt(&self.configuration, &other.configuration)
            && ptr_eq_opt(&self.preview, &other.preview)
            && self.mechanical_state == other.mechanical_state
            && self.auto_ports == other.auto_ports
            && self.hole_loaded == other.hole_loaded
            && self.part_mounting == other.part_mounting
            && self.pair_counterpart == other.pair_counterpart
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
        if instance.mechanical.is_some()
            || (configuration.is_some()
                && instance.construction_ownership == MechanicalConstructionOwnership::Legacy
                && (hardware.shared_construction.is_some()
                    || hardware
                        .instances
                        .iter()
                        .any(|member| member.mechanical.is_some())))
        {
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
    Some(Source {
        part_mounting: configuration
            .as_ref()
            .map_or_else(Vec::new, |config| {
                part_mounting::part_mounting_rows(effective, &config.board_id)
            })
            .into(),
        pair_counterpart: instance_id.and_then(|id| {
            stored.hardware.as_ref()?.pairs.iter().find_map(|pair| {
                let [first, second] = &pair.members;
                if first == id {
                    Some(second.clone())
                } else if second == id {
                    Some(first.clone())
                } else {
                    None
                }
            })
        }),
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

struct AcceptedResolution {
    settled: bool,
    current: Option<Rc<MechanicalAssembly>>,
    previous: Option<Rc<MechanicalAssembly>>,
}

#[cfg(all(test, not(target_arch = "wasm32")))]
thread_local! {
    pub(super) static SETTINGS_RESOLVES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(not(target_arch = "wasm32"))]
fn use_accepted_resolution(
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
fn use_accepted_resolution(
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
            #[cfg(target_arch = "wasm32")]
            boardstudio_web_runtime::platform::sleep(25).await;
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

/// Project mechanical settings state for the Case workspace and Setup Guide.
pub fn use_mechanical_settings(
    case_state: crate::workspace::CaseWorkspaceState,
    on_show_finding: EventHandler<String>,
) -> MechanicalSettingsState {
    let store = use_app_store();
    let runtime = store.runtime();
    let workspace = store.workspace;
    let instance_selection = store.instance_selection;
    let case_selection = case_state.selection();
    // Subscribe without cloning the slices or holding a borrow across hooks.
    let _snapshot_meta = (store.snapshot_meta)();
    drop(store.document.read());
    drop(store.scene.read());
    let _scope = (store.scope)();
    let _durability = (store.durability)();
    let _lifecycle = (store.lifecycle)();
    // Presence-only: `editable` / `generation_ready` check `is_none()` on the
    // live model, so subscribe to the deduped presence memos instead of the
    // per-drag-frame `gesture` / `display_preview` slices.
    let _has_gesture = (store.has_gesture)();
    let _is_previewing = (store.is_previewing)();
    let in_case = workspace() == Workspace::Case;
    // Outside Case, no CAD preview subscriptions are kept active.
    if in_case {
        drop(store.previews.cad_scene.read());
        let _model_delivery_tick = (store.previews.model_delivery_tick)();
    }
    let request_sequence = case_state.request_sequence();
    let mut feedback = case_state.feedback();
    let mut hole = use_signal(|| None::<Rc<PartDefinition>>);
    let mut hole_error = use_signal(|| None::<String>);
    let mut hole_loading = use_signal(|| false);
    let retry_hole = use_callback(move |()| {
        if *hole_loading.peek() || hole.peek().is_some() {
            return;
        }
        hole_loading.set(true);
        hole_error.set(None);
        spawn(async move {
            #[cfg(target_arch = "wasm32")]
            boardstudio_web_runtime::platform::yield_for_paint().await;
            match parts::load_mounting_hole_definition().await {
                Ok(definition) => hole.set(Some(definition)),
                Err(error) => hole_error.set(Some(error)),
            }
            hole_loading.set(false);
        });
    });
    use_effect(move || retry_hole.call(()));

    // Read-only projection: clone only the accepted snapshot plus the active
    // board/instance ids, not the whole `ReadModel`.
    let current = runtime.with_model(|model| {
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
    });
    let feedback_scope = current.as_ref().map(|(_, scope)| scope.clone());
    use_effect(use_reactive((&feedback_scope,), move |_| {
        if !feedback.peek().is_empty() {
            feedback.set(Rc::from([]));
        }
    }));
    let key = current
        .as_ref()
        .filter(|_| in_case)
        .map(|(accepted, scope)| SnapshotKey {
            scope: scope.clone(),
            token: accepted.token,
            revision: accepted.document.revision,
        });
    let AcceptedResolution {
        settled: resolution_settled,
        current: resolution,
        previous: previous_resolution,
    } = use_accepted_resolution(&key, &runtime, workspace);
    let mut source = use_memo(use_reactive((&key,), {
        let runtime = runtime.clone();
        move |(key,)| project_source(&runtime, store, &key?)
    }))();

    let hole_loaded = hole().is_some();
    if let Some(source) = source.as_mut() {
        source.hole_loaded = hole_loaded;
    }
    let configuration = source
        .as_ref()
        .and_then(|source| source.configuration.clone());
    let configured = current.as_ref().is_some_and(|(_, scope)| {
        configuration
            .as_deref()
            .is_some_and(|config| config.board_id == scope.board_id)
    });
    let admission_key = key.as_ref().filter(|_| resolution_settled).cloned();
    let admission_ready = use_memo(use_reactive((&admission_key, &configured), {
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
    }))();

    // Read-only lifecycle projection without cloning the whole `ReadModel`.
    let (lifecycle, durability, quiet_model, instance_current) = runtime.with_model(|model| {
        (
            model.lifecycle.clone(),
            model.durability.clone(),
            model.display_preview.is_none() && model.gesture.is_none(),
            instance_selection.is_current(model),
        )
    });
    let saved = lifecycle == Lifecycle::Ready
        && matches!(
            durability,
            Durability::Saved { .. } | Durability::Saving { .. }
        );
    let admitted = in_case && instance_current;
    let editable = admitted && saved && quiet_model;

    let scene = runtime.cad_scene();
    let exact_scene = current.as_ref().and_then(|(accepted, scope)| {
        scene.clone().filter(|scene| {
            scene.is_exact() && scene.scope == *scope && scene.token == accepted.token
        })
    });
    let display_scene = current.as_ref().and_then(|(_, scope)| {
        scene.clone().filter(|scene| {
            crate::case_generation_lifecycle::same_owner_completed_scene_for_display(
                scene.fidelity,
                &scene.scope,
                scope,
            )
        })
    });
    let previous_geometry = current
        .as_ref()
        .zip(display_scene.as_ref())
        .is_some_and(|((accepted, _), scene)| scene.token != accepted.token)
        || (resolution.is_none() && previous_resolution.is_some());
    let current_assembly = resolution.clone().or_else(|| {
        exact_scene
            .as_ref()
            .and_then(|scene| scene.mechanical.clone())
    });
    let display_assembly = display_scene
        .as_ref()
        .and_then(|scene| scene.mechanical.clone())
        .or(previous_resolution);
    let internal_gasket = configuration
        .as_ref()
        .is_some_and(|config| config.internal_gasket.is_some());
    let rows = project_scene_rows(
        display_assembly.as_deref(),
        current_assembly.as_deref(),
        internal_gasket,
        previous_geometry,
    )
    .unwrap_or_default();
    let suggested: Rc<[Mount]> = current_assembly
        .as_ref()
        .map(|assembly| assembly.suggested_mounts.clone())
        .unwrap_or_default()
        .into();
    let suggested_suspension: Rc<[Mount]> = current_assembly
        .as_ref()
        .map(|assembly| assembly.suggested_suspension_mounts.clone())
        .unwrap_or_default()
        .into();
    let commit: ScopedCommit = use_scoped_commit(runtime.clone());
    // Stable across renders: `commit`, `hole` and `feedback` are hook-owned
    // handles, and the body re-reads live runtime state per request.
    let on_request = use_callback({
        let runtime = runtime.clone();
        move |request: MechanicalSettingsRequest| {
            let field = Some(request.field_id.as_str());
            let result = (|| {
                // Read-only projection: clone only the accepted snapshot,
                // not the whole `ReadModel`.
                let accepted = runtime
                    .with_model(|model| model.accepted.clone())
                    .ok_or("No accepted keyboard.")?;
                if matches!(
                    request.edit,
                    MechanicalSettingsEdit::Change(MechanicalSettingsPatch::InitializeClosures)
                ) {
                    if !request.identity.matches_snapshot(&accepted) {
                        return Err(
                            "The keyboard changed; review the settings and try again.".into()
                        );
                    }
                    let hole_def = hole
                        .peek()
                        .clone()
                        .ok_or("Mounting-hole catalogue definition is not loaded yet.")?;
                    runtime
                        .sync_pcb_mount_requirements(
                            request.identity.scope.clone(),
                            accepted.token,
                            accepted.document.revision,
                            (*hole_def).clone(),
                        )
                        .map(|_| ())?;
                    return Ok(());
                }
                let resolver = plan_patch(&request, hole.peek().clone(), &accepted)?;
                let scoped = request.identity.clone();
                let scope = request.identity.scope.clone();
                let (live, stale) = if is_reviewed_link(&request.edit) {
                    // Reviewed link/mirror actions stay admitted across unrelated
                    // edits: document-scoped commit, fingerprint already checked.
                    (
                        LiveOwner::document(Some(&scope)),
                        "The Case scope changed since this pair action was submitted; review it again.",
                    )
                } else {
                    (
                        LiveOwner::snapshot(Some(&scope)),
                        "The keyboard changed; review the settings and try again.",
                    )
                };
                commit
                    .commit_or_report(&scoped, live, stale, "mechanical-settings", field, || {
                        resolver
                    })
                    .map(|_| ())
            })();
            let (state, message) = match result {
                Ok(_) => (MechanicalSettingsFeedbackState::Landed, None),
                Err(message) => (MechanicalSettingsFeedbackState::Failed, Some(message)),
            };
            if runtime.scope().as_ref() == Some(&request.identity.scope) {
                feedback.set(Rc::from([MechanicalSettingsFeedback {
                    request_id: request.request_id,
                    field_id: request.field_id,
                    state,
                    message,
                }]));
            }
        }
    });

    let generation_ready = current.as_ref().is_some_and(|(accepted, _)| {
        admitted
            && (!configured
                || resolution.as_ref().is_some_and(|assembly| {
                    !assembly.generation_blocked
                        && !assembly
                            .diagnostics
                            .iter()
                            .any(|finding| finding.severity == Severity::Error)
                }))
            && admission_ready
            && lifecycle == Lifecycle::Ready
            && matches!(
                durability,
                Durability::Saved { revision } | Durability::Saving { revision }
                    if revision == accepted.document.revision
            )
            && quiet_model
    });

    // Stable across renders so `MechanicalProfileExtractionPort`'s `Rc::ptr_eq`
    // stays equal across unchanged `CaseWorkspace` renders.
    let extract_profile_port = use_hook({
        let runtime = runtime.clone();
        move || extract_port(&runtime)
    });

    // Stable across renders; the scope is read live so layer selection never
    // targets a stale projection.
    let on_select_layer = use_callback(move |id: String| {
        if let Some(scope) = (*store.scope.peek()).clone() {
            case_selection.select_layer(scope, id);
        }
    });

    let active = current.filter(|_| in_case).zip(source).map(|((accepted, scope), source)| {
        let mismatch = configuration
            .as_ref()
            .filter(|config| config.board_id != scope.board_id)
            .map(|config| {
                accepted
                    .document
                    .boards
                    .iter()
                    .find(|board| board.id == config.board_id)
                    .map_or_else(|| config.board_id.clone(), |board| board.name.clone())
            });
        let supports = current_assembly
            .as_deref()
            .or(display_assembly.as_deref())
            .into_iter()
            .flat_map(|assembly| assembly.gasket_supports.iter());
        let supports_previous = current_assembly.is_none() && previous_geometry;
        let gasket_supports: Vec<_> = supports
            .cloned()
            .map(|support| MechanicalGasketSupportRow {
                support,
                is_previous: supports_previous,
            })
            .collect();
        let identity = ScopedOwner::new(scope.clone(), accepted.token, accepted.document.revision);
        let disabled_reason = (!editable)
            .then(|| {
                if !in_case {
                    "Mechanical settings are available in the Case workspace."
                } else if !admitted {
                    "Wait for physical assembly selection before changing mechanical settings."
                } else if !saved {
                    "Wait for the accepted document to finish opening or recover it before editing mechanical settings."
                } else {
                    "Finish or cancel the active edit before changing mechanical settings."
                }
                .to_owned()
            })
            .or_else(|| {
                mismatch.as_ref().map(|_| {
                    "Show the configured board before changing its mechanical settings.".to_owned()
                })
            });
        let status = MechanicalEditStatus {
            identity,
            editable: editable && mismatch.is_none(),
            disabled_reason,
            mismatch,
            transport: accepted
                .document
                .hardware
                .as_ref()
                .map_or(HardwareTransport::None, |hardware| hardware.transport),
            request_sequence,
            on_request,
        };
        let scene_data = MechanicalSceneData {
            layers: rows.layers.into(),
            gasket_supports: gasket_supports.into(),
            fit_parts: rows.fit_parts.into(),
            fit_parts_resolved: current_assembly.is_some(),
            hardware_mounts: rows.hardware_mounts.into(),
            suggested_mounts: suggested,
            suggested_suspension_mounts: suggested_suspension,
            findings: current_assembly
                .as_ref()
                .map(|assembly| assembly.diagnostics.clone())
                .unwrap_or_default()
                .into(),
            quick_fixes: current_assembly
                .as_ref()
                .map(|assembly| assembly.dfm_quick_fixes.clone())
                .unwrap_or_default()
                .into(),
            assembly: current_assembly.clone(),
        };
        (status, source, extract_profile_port.clone(), scene_data)
    });

    let (status, source_data, extract_profile, scene_data) = match active {
        Some((status, source, extract, scene)) => {
            (Some(status), Some(source), Some(extract), Some(scene))
        }
        None => (None, None, None, None),
    };

    MechanicalSettingsState {
        generation_ready,
        status,
        source: source_data,
        extract_profile,
        scene: scene_data,
        feedback,
        hole_error: hole_error(),
        retry_hole,
        resolution_settled,
        hole: hole(),
        on_select_layer,
        on_show_finding,
    }
}

/// Reads one KiCad part's geometry layers for the custom-profile editor.
fn extract_port(runtime: &Rc<Runtime>) -> MechanicalProfileExtractionPort {
    let runtime = runtime.clone();
    MechanicalProfileExtractionPort(Rc::new(move |definition_id, mappings| {
        let runtime = runtime.clone();
        Box::pin(async move {
            let accepted = runtime
                .model()
                .accepted
                .ok_or("The accepted Case profile scope is no longer available.")?;
            let source = accepted
                .document
                .definitions
                .iter()
                .find(|definition| definition.id == definition_id)
                .and_then(|definition| definition.kicad_source.as_ref())
                .map(|source| source.source.clone())
                .ok_or("The selected part has no KiCad source geometry.")?;
            runtime.extract_mechanical_profile(source, mappings, 0.005)
        })
    }))
}

/// Whether `edit` is a reviewed link/mirror pair action: admitted by its
/// reviewed fingerprint across unrelated edits instead of the snapshot.
pub(super) fn is_reviewed_link(edit: &MechanicalSettingsEdit) -> bool {
    let change = match edit {
        MechanicalSettingsEdit::Change(change) => change,
        MechanicalSettingsEdit::Reviewed { change, .. } => change,
    };
    matches!(
        change,
        MechanicalSettingsPatch::RejoinFeatureMember { .. }
            | MechanicalSettingsPatch::LinkMirrorPair { .. }
    )
}

/// Validate the request against the accepted snapshot and plan its resolver.
/// Reviewed link/mirror pair actions admit their reviewed fingerprint across
/// unrelated edits; every other patch requires the exact snapshot the panel was
/// projected from, checked via [`ScopedOwner::matches_snapshot`].
pub(super) fn plan_patch(
    request: &MechanicalSettingsRequest,
    hole: Option<Rc<PartDefinition>>,
    accepted: &AcceptedSnapshot,
) -> Result<EditResolver, String> {
    let identity = &request.identity;
    let (change, review) = match &request.edit {
        MechanicalSettingsEdit::Change(change) => (change, None),
        MechanicalSettingsEdit::Reviewed {
            change,
            fingerprint,
        } => (change, Some(fingerprint)),
    };
    if is_reviewed_link(&request.edit) {
        let current =
            reviewed_fingerprint(&accepted.document, &accepted.scene.board_contours, change)?;
        if review != Some(&current) {
            return Err(
                "The reviewed inputs changed since this pair action was submitted; review it again."
                    .into(),
            );
        }
    } else if !identity.matches_snapshot(accepted) {
        return Err("The keyboard changed; review the settings and try again.".into());
    }
    let (target, owner) = match &identity.scope.instance_id {
        Some(id) => (
            MechanicalTarget::Instance {
                instance_id: id.clone(),
            },
            id.clone(),
        ),
        None => (
            MechanicalTarget::Board {
                board_id: identity.scope.board_id.clone(),
            },
            identity.scope.board_id.clone(),
        ),
    };
    // The mounting-hole template travels only with edits Core projects into
    // generated PCB holes. Ordinary settings edits carry `None` so they can
    // never adopt holes as a side effect; adoption runs through closure
    // actions and `Runtime::sync_pcb_mount_requirements`.
    let mounting_hole = requires_projection(change)
        .then_some(hole)
        .flatten()
        .map(|definition| Box::new((*definition).clone()));
    let edit = MechanicalEdit {
        target,
        change: change.clone(),
        mounting_hole,
    };
    let resolver = EditResolver::new("mechanical-settings", move |accepted: &AcceptedSnapshot| {
        match evaluate_edit(&accepted.document, &accepted.scene.board_contours, &edit) {
            Ok(MechanicalEditDisposition::Unchanged) => return Resolution::Unchanged,
            Ok(MechanicalEditDisposition::Retire) => {
                return Resolution::Retire("The mechanical target is no longer available.".into());
            }
            // A malformed value stays a Core edit error: submitting lets Core report it.
            Ok(MechanicalEditDisposition::Changed) | Err(_) => {}
        }
        Resolution::submit(
            vec![owner.clone()],
            EditOperation::ApplyMechanicalEdit {
                edit: Box::new(edit.clone()),
            },
        )
    });
    Ok(resolver)
}
