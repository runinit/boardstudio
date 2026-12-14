use super::*;

mod request;
mod scene;
mod source;

#[cfg(all(test, not(target_arch = "wasm32")))]
pub(super) use request::plan_patch;
use request::use_settings_request;
use scene::SceneAssemblies;
#[cfg(all(test, not(target_arch = "wasm32")))]
pub(super) use source::SETTINGS_RESOLVES;
use source::{
    AcceptedResolution, SnapshotKey, accepted_current, use_accepted_resolution,
    use_admission_ready, use_projected_source,
};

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
    Sequence(Vec<MechanicalSettingsPatch>),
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
    pub(crate) hardware_mounts: Rc<[MountChoice]>,
    pub(crate) suggested_mounts: Rc<[ClosureMount]>,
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
    pub(crate) hole_error: Option<String>,
    pub(crate) retry_hole: EventHandler<()>,
    /// Mechanical resolution settled for the current snapshot (settings are
    /// ready). Necessary but not sufficient for [`Self::generation_ready`],
    /// which additionally requires admission, saved durability and idle
    /// generation. A transient `!saved` window must keep holding the
    /// retained same-scope scene rather than falling back to draft.
    pub(crate) resolution_settled: bool,
    pub(crate) hole: Option<Rc<PartDefinition>>,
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
    pub(super) switch_access_mm: f64,
    pub(super) part_mounting: Rc<[part_mounting::PartMountingRow]>,
}

impl PartialEq for Source {
    fn eq(&self, other: &Self) -> bool {
        ptr_eq_opt(&self.configuration, &other.configuration)
            && ptr_eq_opt(&self.preview, &other.preview)
            && self.mechanical_state == other.mechanical_state
            && self.auto_ports == other.auto_ports
            && self.hole_loaded == other.hole_loaded
            && self.switch_access_mm == other.switch_access_mm
            && self.part_mounting == other.part_mounting
    }
}

/// Project mechanical settings state for the Case workspace and Setup Guide.
pub fn use_mechanical_settings(
    case_state: crate::workspace::CaseWorkspaceState,
    on_show_finding: EventHandler<String>,
) -> MechanicalSettingsState {
    let _span = boardstudio_web_runtime::perf::PerfSpan::new("bs:case_settings_project");
    let store = use_app_store();
    let runtime = store.runtime();
    let workspace = store.workspace;
    let case_selection = case_state.selection();
    let _snapshot_meta = (store.snapshot_meta)();
    let _scope = (store.scope)();
    let in_case = use_memo(move || workspace() == Workspace::Case)();
    // Outside Case, no CAD preview subscriptions are kept active.
    if in_case {
        drop(store.previews.cad_scene.read());
    }
    // Editing treats Saving and Saved identically. Keep that transition local to
    // the build controls, which require fully saved durability to launch a job.
    let editable_revision = use_memo(move || match ((store.lifecycle)(), (store.durability)()) {
        (Lifecycle::Ready, Durability::Saved { revision } | Durability::Saving { revision }) => {
            Some(revision)
        }
        _ => None,
    })();
    let quiet_model = use_memo(move || !(store.has_gesture)() && !(store.is_previewing)())();
    let instance_current =
        crate::workspace::use_case_instance_current(store, store.instance_selection)();
    let request_sequence = case_state.request_sequence();
    let mut feedback = case_state.feedback();
    let hole = use_mounting_hole();
    // Production mounts PlacementDraftController at the router (web/src/shell/router.rs), so this hook forwards the single loaded mounting-hole definition to it.
    let placement = try_use_context::<crate::case_viewport::PlacementDraftController>();
    use_effect(move || {
        if let (Some(placement), Some(definition)) = (placement, (hole.definition)()) {
            placement.set_mounting_hole(Some(definition));
        }
    });

    let current = accepted_current(&runtime);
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
    let mut source = use_projected_source(&runtime, store, &key);

    let hole_loaded = (hole.definition)().is_some();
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
    let admission_ready = use_admission_ready(&runtime, store, &admission_key, configured);

    let gate = EditGate {
        in_case,
        admitted: in_case && instance_current,
        saved: editable_revision.is_some(),
        quiet: quiet_model,
    };
    let assemblies = SceneAssemblies::project(
        current.as_ref(),
        runtime.cad_scene(),
        resolution.clone(),
        previous_resolution,
    );
    let internal_gasket = configuration
        .as_ref()
        .is_some_and(|config| config.architecture.is_gasket());
    let on_request = use_settings_request(&runtime, hole.definition, feedback);

    let generation_ready = current.as_ref().is_some_and(|(accepted, _)| {
        gate.admitted
            && (!configured
                || resolution.as_ref().is_some_and(|assembly| {
                    !assembly.generation_blocked
                        && !assembly
                            .diagnostics
                            .iter()
                            .any(|finding| finding.severity == Severity::Error)
                }))
            && admission_ready
            && editable_revision == Some(accepted.document.revision)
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

    let active = current
        .filter(|_| in_case)
        .zip(source)
        .map(|((accepted, scope), source)| {
            let status = gate.status(
                &accepted,
                &scope,
                configuration.as_deref(),
                request_sequence,
                on_request,
            );
            let scene_data = assemblies.scene_data(internal_gasket);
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
        hole_error: (hole.error)(),
        retry_hole: hole.retry,
        resolution_settled,
        hole: (hole.definition)(),
        on_select_layer,
        on_show_finding,
    }
}

/// Mounting-hole catalogue definition, loaded after paint and retryable.
struct MountingHole {
    definition: Signal<Option<Rc<PartDefinition>>>,
    error: Signal<Option<String>>,
    retry: EventHandler<()>,
}

fn use_mounting_hole() -> MountingHole {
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
    MountingHole {
        definition: hole,
        error: hole_error,
        retry: retry_hole,
    }
}

/// Whether the panel may submit edits this render, and why not.
#[derive(Clone, Copy)]
struct EditGate {
    in_case: bool,
    admitted: bool,
    saved: bool,
    quiet: bool,
}

impl EditGate {
    fn status(
        self,
        accepted: &AcceptedSnapshot,
        scope: &Scope,
        configuration: Option<&MechanicalConfiguration>,
        request_sequence: CopyValue<u64>,
        on_request: EventHandler<MechanicalSettingsRequest>,
    ) -> MechanicalEditStatus {
        let mismatch = configuration
            .filter(|config| config.board_id != scope.board_id)
            .map(|config| {
                accepted
                    .document
                    .boards
                    .iter()
                    .find(|board| board.id == config.board_id)
                    .map_or_else(|| config.board_id.clone(), |board| board.name.clone())
            });
        let editable = self.admitted && self.saved && self.quiet;
        let disabled_reason = (!editable)
            .then(|| {
                if !self.in_case {
                    "Mechanical settings are available in the Case workspace."
                } else if !self.admitted {
                    "Wait for physical assembly selection before changing mechanical settings."
                } else if !self.saved {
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
        MechanicalEditStatus {
            identity: ScopedOwner::new(scope.clone(), accepted.token, accepted.document.revision),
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
        }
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
