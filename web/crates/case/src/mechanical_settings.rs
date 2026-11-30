//! Case mechanical inspector: declarative field sections over the accepted configuration.
//!
//! `use_mechanical_settings` projects the accepted snapshot into [`MechanicalSettingsState`] and
//! commits each request synchronously through `Runtime::commit`; [`MechanicalSettings`] reads that
//! state from Dioxus context (alongside [`CaseSelection`]) and renders the sections directly.
//! The 3D viewer reads the same state for its handles.
use crate::mechanical_fits::{ClosureHardwareSection, HardwareAndFitsSection};
use crate::mechanical_layers::{
    ContextualLayerInspector, GasketSupportInspector, ResolvedStack, StackupPreview,
};
use crate::mechanical_pair::{
    MechanicalPairFeatureRow, MechanicalPairLinkOption, MechanicalPairProjectionPort, link_preview,
    pair_link_options_cached, pair_projection_cached, reviewed_fingerprint,
};
pub use crate::mechanical_profiles::MechanicalProfileExtractionPort;
use crate::mechanical_profiles::{ManufacturingSection, ProfileSection};
pub use crate::mechanical_projection::*;
pub use crate::mechanical_rules::MechanicalSettingsPatchExt;
use crate::mechanical_rules::dimension_range;
use crate::pair_controls::{PairLinkControls, PairMemberRemoval, PairRowControls};
use crate::parts;
use crate::shared_viewer::CaseSelection;
use boardstudio_application::{
    AcceptedSnapshot, Durability, EditResolver, Lifecycle, Resolution, Scope, SnapshotToken,
};
pub use boardstudio_core_mechanical::mechanical::change::{
    MechanicalChange as MechanicalSettingsPatch, MechanicalDimension, MechanicalMountCollection,
};
use boardstudio_core_mechanical::mechanical::change::{MechanicalEdit, MechanicalTarget};
use boardstudio_core_mechanical::mechanical::edit::{default_configuration, requires_projection};
use boardstudio_core_mechanical::mechanical::{
    DEFAULT_BOTTOM_FOAM_THICKNESS, MechanicalEditDisposition, default_plate_foam_thickness,
    evaluate_edit,
};
use boardstudio_model::model::{
    DfmQuickFix, EditOperation, Finding, GasketPlacement, HardwareTransport, MechanicalAssembly,
    MechanicalBottomStyle, MechanicalConfiguration, MechanicalConstructionOwnership,
    MechanicalGasketAnchor, MechanicalGasketSupport, MechanicalMount, Mount, MountKind,
    PartDefinition, PlateMethod, Severity,
};
use boardstudio_web_host::cad_jobs::captured_case_inputs_cached;
#[cfg(target_arch = "wasm32")]
use boardstudio_web_host::cad_jobs::try_resolved_mechanical_cached;
use boardstudio_web_ui_model::{ScopedOwner, Workspace, use_app_store};
use boardstudio_web_ui_shared::inspector_fields::{
    InspectorSection, NumericField, SelectField, ToggleField,
};
use boardstudio_web_ui_shared::inspector_primitives::{FindingCard, SectionHeading};
use boardstudio_web_ui_shared::scoped_commit::{LiveOwner, ScopedCommit, use_scoped_commit};
use boardstudio_web_ui_shared::ui::{
    alert::{Alert, AlertVariant},
    button::{Button, ButtonSize, ButtonVariant},
    callout::{Callout, CalloutVariant},
};
use dioxus::prelude::*;
use std::rc::Rc;

use crate::runtime::Runtime;

mod architecture;
mod attachments;
mod exterior_profile;
mod gasket;
mod part_mounting;
mod tray;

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

pub(crate) fn gasket_anchor(support: &MechanicalGasketSupport) -> MechanicalGasketAnchor {
    MechanicalGasketAnchor {
        id: support.id.clone(),
        region_id: support.region_id.clone(),
        outline_key: support.outline_key.clone(),
        anchor: support.anchor,
        length: Some(support.length),
        width: Some(support.width),
        placement: Some(GasketPlacement::User),
        unlinked: support.unlinked,
    }
}

pub(crate) fn gasket_support_id(layer: &str) -> Option<&str> {
    let (id, side) = layer.strip_prefix("gasket:")?.rsplit_once(':')?;
    matches!(side, "lower" | "upper").then_some(id)
}

pub(crate) fn gasket_group<T>(supports: &[T]) -> Option<&'static str> {
    (!supports.is_empty()).then_some("gaskets")
}

pub(crate) fn is_gasket_layer<T>(layer: &str, supports: &[T], id: impl Fn(&T) -> &str) -> bool {
    gasket_group(supports) == Some(layer)
        || gasket_support_id(layer)
            .is_some_and(|key| supports.iter().any(|support| id(support) == key))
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

#[derive(Clone, PartialEq)]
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
    /// The Case preview may generate: nothing it depends on is still being prepared or edited.
    pub generation_ready: bool,
    pub(crate) status: Option<MechanicalEditStatus>,
    pub(crate) source: Option<Source>,
    pub(crate) extract_profile: Option<MechanicalProfileExtractionPort>,
    pub(crate) scene: Option<MechanicalSceneData>,
    pub(crate) feedback: Signal<Rc<[MechanicalSettingsFeedback]>>,
    hole_error: Option<String>,
    retry_hole: EventHandler<()>,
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
        let accepted = runtime.model().accepted?;
        (accepted.token == self.token && accepted.document.revision == self.revision)
            .then_some(accepted)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum MechanicalState {
    Auto,
    Authored,
    Disabled,
}

/// Everything projected from the accepted document for one scope, token and revision.
#[derive(Clone, PartialEq)]
pub(crate) struct Source {
    configuration: Option<Rc<MechanicalConfiguration>>,
    preview: Option<Rc<MechanicalConfiguration>>,
    mechanical_state: MechanicalState,
    auto_ports: Rc<[AutoPortRow]>,
    hole_loaded: bool,
    profiles: Rc<[MechanicalProfileChoice]>,
    profile_targets: Rc<[MechanicalProfileTargetChoice]>,
    process_targets: Rc<[MechanicalProcessTarget]>,
    part_mounting: Rc<[part_mounting::PartMountingRow]>,
    stabilizer_fits: Rc<[MechanicalStabilizerFit]>,
    pair_features: Option<Rc<[MechanicalPairFeatureRow]>>,
    pair_counterpart: Option<String>,
    pair_link_options: Option<Rc<[MechanicalPairLinkOption]>>,
    pair_port: Option<MechanicalPairProjectionPort>,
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
        profiles: configuration
            .as_deref()
            .map_or_else(Vec::new, |config| profile_choices(effective, config))
            .into(),
        profile_targets: profile_targets(&resolved, &key.scope.board_id, configuration.as_deref())
            .into(),
        process_targets: configuration
            .as_deref()
            .map_or_else(Vec::new, |config| process_targets(config, None))
            .into(),
        part_mounting: configuration
            .as_ref()
            .map_or_else(Vec::new, |config| {
                part_mounting::part_mounting_rows(effective, &config.board_id)
            })
            .into(),
        stabilizer_fits: configuration
            .as_deref()
            .map_or_else(Vec::new, |config| stabilizer_fits(&resolved, config))
            .into(),
        pair_counterpart: None,
        pair_features: None,
        pair_link_options: None,
        pair_port: None,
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

#[cfg(all(test, not(target_arch = "wasm32")))]
thread_local! {
    static SETTINGS_RESOLVES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(not(target_arch = "wasm32"))]
fn use_accepted_resolution(
    key: &Option<SnapshotKey>,
    runtime: &Rc<Runtime>,
    _workspace: Signal<Workspace>,
) -> (bool, Option<Rc<MechanicalAssembly>>) {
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
    (true, resolution)
}

#[cfg(target_arch = "wasm32")]
fn use_accepted_resolution(
    key: &Option<SnapshotKey>,
    runtime: &Rc<Runtime>,
    workspace: Signal<Workspace>,
) -> (bool, Option<Rc<MechanicalAssembly>>) {
    let mut deferred = use_signal(|| None::<(SnapshotKey, Option<Rc<MechanicalAssembly>>)>);
    let has_resolved_scope = use_hook(|| Rc::new(std::cell::RefCell::new(None::<Scope>)));
    let warm = use_memo(use_reactive((key,), {
        let runtime = runtime.clone();
        let has_resolved_scope = has_resolved_scope.clone();
        move |(key,)| {
            let key = key?;
            let accepted = key.accepted(&runtime)?;
            if let Some((assembly, _)) = try_resolved_mechanical_cached(&accepted, &key.scope) {
                *has_resolved_scope.borrow_mut() = Some(key.scope.clone());
                return Some(assembly);
            }
            // Only defer by 1 paint frame on cold Case tab entry for a new
            // scope; same-scope edits resolve synchronously so draft preview
            // renders on the same frame without a 1-frame unresolved flicker.
            if has_resolved_scope.borrow().as_ref() == Some(&key.scope) {
                return runtime
                    .resolve_accepted_mechanical_settings(accepted, key.scope)
                    .ok()
                    .map(|(assembly, _)| assembly);
            }
            None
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
        let has_resolved_scope = has_resolved_scope.clone();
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
                .resolve_accepted_mechanical_settings(accepted, key.scope.clone())
                .ok()
                .map(|(assembly, _)| assembly);
            *has_resolved_scope.borrow_mut() = Some(key.scope.clone());
            deferred.set(Some((key, assembly)));
        })));
    }));
    if let Some(assembly) = warm {
        return (true, Some(assembly));
    }
    // A completed miss also unblocks legacy admission, which can have no assembly.
    let deferred = deferred.read();
    match deferred
        .as_ref()
        .filter(|(resolved, _)| Some(resolved) == key.as_ref())
    {
        Some((_, assembly)) => (true, assembly.clone()),
        None => (false, None),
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
    // Targeted subscriptions replacing the blanket runtime-version read. Values
    // below stay live runtime reads.
    let _snapshot_meta = (store.snapshot_meta)();
    let _document = store.document.read().clone();
    let _scene = store.scene.read().clone();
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
        let _cad_scene = store.previews.cad_scene.read().clone();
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

    let model = runtime.model();
    let current = model
        .accepted
        .clone()
        .zip(runtime.scope())
        .filter(|(accepted, scope)| {
            scope.session_epoch == accepted.session_epoch
                && scope.document_id == accepted.document.id
                && scope.board_id == model.active_board_id
                && scope.instance_id == model.active_instance_id
                && accepted.scene.revision == accepted.document.revision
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
    let (resolution_settled, resolution) = use_accepted_resolution(&key, &runtime, workspace);
    let mut source = use_memo(use_reactive((&key,), {
        let runtime = runtime.clone();
        move |(key,)| project_source(&runtime, store, &key?)
    }))();

    // Both pair review and admission can resolve linked gaskets. Keep them off
    // the cold render as well, but changing the hole only refreshes link options.
    let pair_key = key
        .as_ref()
        .filter(|key| resolution_settled && key.scope.instance_id.is_some())
        .cloned();
    let pair = use_memo(use_reactive((&pair_key,), {
        let runtime = runtime.clone();
        move |(key,)| {
            let key = key?;
            let projection = pair_projection_cached(&key.accepted(&runtime)?, &key.scope)?;
            let counterpart = projection
                .members
                .into_iter()
                .find(|member| key.scope.instance_id.as_ref() != Some(member));
            let features: Rc<[MechanicalPairFeatureRow]> = projection.features.into();
            Some((counterpart, features))
        }
    }))();
    let hole_loaded = hole().is_some();
    let link_key = pair_key.as_ref().filter(|_| pair.is_none());
    let links = use_memo(use_reactive((&link_key.cloned(), &hole_loaded), {
        let runtime = runtime.clone();
        move |(key, _)| {
            let key = key?;
            let accepted = key.accepted(&runtime)?;
            let hole = hole.peek().clone();
            let options: Rc<[MechanicalPairLinkOption]> =
                pair_link_options_cached(&accepted, &key.scope, hole.as_deref()).into();
            let port = MechanicalPairProjectionPort(Rc::new(move |change| {
                link_preview(
                    &accepted.document,
                    &accepted.scene.board_contours,
                    change,
                    hole.as_deref(),
                )
            }));
            Some((options, port))
        }
    }))();
    if let Some(source) = source.as_mut() {
        source.hole_loaded = hole_loaded;
        if let Some((counterpart, features)) = pair {
            source.pair_counterpart = counterpart;
            source.pair_features = Some(features);
        }
        if let Some((options, port)) = links {
            source.pair_link_options = Some(options);
            source.pair_port = Some(port);
        }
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

    let saved = model.lifecycle == Lifecycle::Ready
        && matches!(
            model.durability,
            Durability::Saved { .. } | Durability::Saving { .. }
        );
    let admitted = in_case && instance_selection.is_current(&model);
    let editable = admitted && saved && model.display_preview.is_none() && model.gesture.is_none();

    let scene = runtime.cad_scene();
    let exact_scene = current.as_ref().and_then(|(accepted, scope)| {
        scene
            .clone()
            .filter(|scene| scene.exact && scene.scope == *scope && scene.token == accepted.token)
    });
    let display_scene = current.as_ref().and_then(|(_, scope)| {
        scene.clone().filter(|scene| {
            crate::case_generation_lifecycle::same_owner_completed_scene_for_display(
                scene.exact,
                &scene.scope,
                scope,
            )
        })
    });
    let previous_geometry = current
        .as_ref()
        .zip(display_scene.as_ref())
        .is_some_and(|((accepted, _), scene)| scene.token != accepted.token);
    let current_assembly = resolution.clone().or_else(|| {
        exact_scene
            .as_ref()
            .and_then(|scene| scene.mechanical.clone().map(Rc::new))
    });
    let display_assembly = display_scene
        .as_ref()
        .and_then(|scene| scene.mechanical.clone());
    let internal_gasket = configuration
        .as_ref()
        .is_some_and(|config| config.internal_gasket.is_some());
    let rows = project_scene_rows(
        display_assembly.as_ref(),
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
                let model = runtime.model();
                let accepted = model.accepted.as_ref().ok_or("No accepted keyboard.")?;
                if matches!(
                    request.edit,
                    MechanicalSettingsEdit::Change(MechanicalSettingsPatch::InitializeClosures)
                ) {
                    if !request.identity.matches_snapshot(accepted) {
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
                let resolver = plan_patch(&request, hole.peek().clone(), accepted)?;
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
            && model.lifecycle == Lifecycle::Ready
            && matches!(
                model.durability,
                Durability::Saved { revision } | Durability::Saving { revision }
                    if revision == accepted.document.revision
            )
            && model.display_preview.is_none()
            && model.gesture.is_none()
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

    let active = current.filter(|_| in_case).zip(source).map(|((accepted, scope), mut source)| {
        // The resolved assembly drives per-part process targets; the projected fallback
        // stands until the first resolution lands.
        let derived_targets = source
            .configuration
            .as_deref()
            .zip(current_assembly.as_deref())
            .map(|(config, assembly)| process_targets(config, Some(assembly)));
        if let Some(targets) = derived_targets {
            source.process_targets = targets.into();
        }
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
            .or(display_assembly.as_ref())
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
fn is_reviewed_link(edit: &MechanicalSettingsEdit) -> bool {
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
fn plan_patch(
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

/// Sends one patch with a fresh request id; `Copy` so every field closure can own it.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Sender {
    identity: ReadSignal<ScopedOwner>,
    sequence: CopyValue<u64>,
    on_request: EventHandler<MechanicalSettingsRequest>,
}

impl Sender {
    pub(crate) fn send(self, patch: MechanicalSettingsPatch) {
        let field = patch.field_id();
        self.submit(field, MechanicalSettingsEdit::Change(patch));
    }

    pub(crate) fn send_reviewed(self, patch: MechanicalSettingsPatch, fingerprint: Option<String>) {
        if let Some(fingerprint) = fingerprint {
            let field = patch.field_id();
            self.submit(
                field,
                MechanicalSettingsEdit::Reviewed {
                    change: patch,
                    fingerprint,
                },
            );
        }
    }

    fn submit(self, field_id: String, edit: MechanicalSettingsEdit) {
        let identity = self.identity.peek().clone();
        submit_settings_request(&identity, self.sequence, self.on_request, field_id, edit);
    }

    pub(crate) fn instance_id(self) -> String {
        self.identity
            .peek()
            .scope
            .instance_id
            .clone()
            .unwrap_or_default()
    }
}

fn submit_settings_request(
    identity: &ScopedOwner,
    mut sequence: CopyValue<u64>,
    on_request: EventHandler<MechanicalSettingsRequest>,
    field_id: String,
    edit: MechanicalSettingsEdit,
) -> bool {
    let Some(request_id) = sequence.peek().checked_add(1) else {
        return false;
    };
    sequence.set(request_id);
    on_request.call(MechanicalSettingsRequest {
        identity: identity.clone(),
        request_id,
        field_id,
        edit,
    });
    true
}

/// A numeric dimension field using the range Core accepts for `field`.
pub(crate) fn dimension(
    label: &str,
    field: MechanicalDimension,
    value: f64,
    mut on_commit: impl FnMut(f64) + 'static,
) -> Element {
    let (min, max, step) = dimension_range(field);
    let unit = if field == MechanicalDimension::HardwareQuantity {
        "pcs"
    } else {
        "mm"
    };
    rsx! { NumericField { key: "{label}", label: label.to_owned(), unit, value, min, max, step, on_commit: move |value: f64| on_commit(if field == MechanicalDimension::HardwareQuantity { value.round() } else { value }) } }
}

/// The patch a plate-foam (PCB-to-plate) toggle commits: off omits the layer
/// (`0.0`); on restores the gap-derived default thickness.
pub(crate) fn plate_foam_toggle_patch(enabled: bool, plate_to_pcb: f64) -> MechanicalSettingsPatch {
    MechanicalSettingsPatch::SetDimension {
        field: MechanicalDimension::PlateFoamThickness,
        value: if enabled {
            default_plate_foam_thickness(plate_to_pcb)
        } else {
            0.0
        },
    }
}

/// The patch a bottom-foam (PCB-to-case) toggle commits: off omits the layer
/// (`0.0`); on restores the shared default thickness.
pub(crate) fn bottom_foam_toggle_patch(enabled: bool) -> MechanicalSettingsPatch {
    MechanicalSettingsPatch::SetDimension {
        field: MechanicalDimension::BottomFoamThickness,
        value: if enabled {
            DEFAULT_BOTTOM_FOAM_THICKNESS
        } else {
            0.0
        },
    }
}

/// Fields inside are natively disabled while the stack is read-only.
#[component]
pub(crate) fn Fields(editable: bool, children: Element) -> Element {
    rsx! { fieldset { class: "m-0 grid min-w-0 gap-2.5 border-0 p-0", disabled: !editable, {children} } }
}

pub(crate) fn finding_list(
    findings: &[Finding],
    on_show: EventHandler<String>,
    errors_only: bool,
) -> Element {
    rsx! {
        div { class: "grid min-w-0 gap-1.5",
            for finding in findings.iter().filter(|finding| !errors_only || finding.severity == Severity::Error).cloned() {
                div { key: "{finding.id}", class: "grid gap-1",
                    FindingCard {
                        title: format!("{:?}", finding.severity),
                        message: finding.message.clone(),
                        is_error: finding.severity == Severity::Error,
                    }
                    Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm, aria_label: "Show finding {finding.id}",
                        onclick: { let id = finding.id.clone(); move |_| on_show.call(id.clone()) }, "Show" }
                }
            }
        }
    }
}

const METHODS: [(PlateMethod, &str); 4] = [
    (PlateMethod::PcbFr4, "PCB FR-4"),
    (PlateMethod::Printed, "3D printed"),
    (PlateMethod::Cnc, "CNC machined"),
    (PlateMethod::CutSheet, "Cut sheet"),
];

pub(crate) fn method_options() -> Vec<(PlateMethod, String)> {
    METHODS
        .iter()
        .map(|(method, label)| (method.clone(), (*label).to_owned()))
        .collect()
}

fn mount_label(kind: &MountKind) -> &'static str {
    if *kind == MountKind::Boss {
        "Boss"
    } else {
        "Hole"
    }
}

fn mount_options() -> Vec<(MechanicalMount, String)> {
    vec![
        (MechanicalMount::Tray, "Tray mount".into()),
        (MechanicalMount::Rigid, "Rigid mount".into()),
        (MechanicalMount::Gasket, "Gasket mount".into()),
    ]
}

/// `(port_id, label)` pairs a new port insert can wrap: automatic part ports
/// plus the daughterboard USB-C corridor when a bay is configured.
pub(crate) fn attachment_port_options(
    auto_ports: &[AutoPortRow],
    daughterboard_id: Option<&str>,
) -> Vec<(String, String)> {
    let mut options: Vec<(String, String)> = auto_ports
        .iter()
        .map(|port| {
            (
                port.part_id.clone(),
                format!("{} · {}", port.label, port.part_id),
            )
        })
        .collect();
    if let Some(id) = daughterboard_id {
        options.push((format!("{id}:usb-c"), "Daughterboard USB-C".into()));
    }
    options
}

#[component]
pub fn MechanicalSettings(
    #[props(default)] basics_only: bool,
    #[props(default)] on_show_finding: Option<EventHandler<String>>,
) -> Element {
    let state = try_use_context::<MechanicalSettingsSlot>().map(|slot| slot.current());
    let Some(state) = state else {
        return rsx! {};
    };
    let (Some(status), Some(source), Some(scene)) = (
        state.status.clone(),
        state.source.clone(),
        state.scene.clone(),
    ) else {
        if basics_only {
            return rsx! { p { role: "status", "Case settings are loading." } };
        }
        return rsx! {};
    };
    rsx! {
        MechanicalSettingsBody {
            state: state,
            status: status,
            source: source,
            scene: scene,
            basics_only: basics_only,
            on_show_finding: on_show_finding,
        }
    }
}

#[component]
pub(crate) fn SavePcbMountingHoles() -> Element {
    let slot = use_context::<MechanicalSettingsSlot>();
    let state = slot.current();
    let status = state.status;
    let enabled = status.as_ref().is_some_and(|status| status.editable)
        && state
            .source
            .as_ref()
            .is_some_and(|source| source.hole_loaded);
    rsx! {
        Button {
            variant: ButtonVariant::Secondary,
            disabled: !enabled,
            onclick: move |_| {
                if let Some(status) = status.as_ref() {
                    let change = MechanicalSettingsPatch::InitializeClosures;
                    submit_settings_request(&status.identity, status.request_sequence, status.on_request,
                        change.field_id(), MechanicalSettingsEdit::Change(change));
                }
            },
            "Save mounting holes to PCB"
        }
    }
}

/// Mounted only while edit status, source and scene all resolve, so the sender
/// memo below never runs conditionally.
#[component]
fn MechanicalSettingsBody(
    state: MechanicalSettingsState,
    status: MechanicalEditStatus,
    source: Source,
    scene: MechanicalSceneData,
    basics_only: bool,
    on_show_finding: Option<EventHandler<String>>,
) -> Element {
    let case_selection = try_use_context::<CaseSelection>();
    let identity = use_memo(use_reactive((&status.identity,), |(identity,)| identity));
    let send = Sender {
        identity: identity.into(),
        sequence: status.request_sequence,
        on_request: status.on_request,
    };

    let wireless_battery = (status.transport == HardwareTransport::Wireless).then(|| {
        "Wireless battery envelopes are managed by the wireless configuration.".to_owned()
    });
    if basics_only {
        if source.mechanical_state == MechanicalState::Disabled {
            return rsx! {
                Button { variant: ButtonVariant::Secondary, disabled: !status.editable,
                    onclick: move |_| send.send(MechanicalSettingsPatch::Enable), "Configure mechanical stack" }
            };
        }
        let Some(config) = source.configuration.filter(|_| status.mismatch.is_none()) else {
            return rsx! { p { role: "status", "Case settings are loading." } };
        };
        let reason = (!status.editable).then(|| "Read-only right now.".to_owned());
        return rsx! {
            section { class: "grid gap-4 border-0 bg-transparent p-0", aria_label: "Basic case setup",
                SelectField::<MechanicalMount> { label: "Mounting style", aria_label: "Case mounting style", value: config.mount.clone(), disabled_reason: reason.clone(),
                    options: mount_options(), on_commit: move |v| send.send(MechanicalSettingsPatch::SetMount(v)) }
                ToggleField { label: "Include a battery", aria_label: "Include a battery", checked: config.battery.is_some(),
                    disabled_reason: wireless_battery.or_else(|| reason.clone()),
                    on_commit: move |v| send.send(MechanicalSettingsPatch::SetBatteryEnabled(v)) }
                SelectField::<PlateMethod> { label: "Case process", aria_label: "Case fabrication process", value: config.method.clone(), disabled_reason: reason,
                    options: method_options(), on_commit: move |v| send.send(MechanicalSettingsPatch::SetMethod(v)) }
            }
        };
    }

    let on_show_finding = on_show_finding.unwrap_or(state.on_show_finding);
    let editable = status.editable;
    let disabled = status.disabled_reason.clone().filter(|_| !editable);
    let banner = rsx! {
        SettingsBanner {
            disabled,
            feedback: state.feedback,
            hole_error: state.hole_error,
            retry_hole: state.retry_hole,
            hole_loaded: source.hole_loaded,
            editable,
            send,
        }
    };

    let Some(config) = source
        .configuration
        .clone()
        .filter(|_| status.mismatch.is_none())
    else {
        if let Some(board) = status.mismatch {
            return rsx! {
                section { aria_label: "Mechanical stack settings",
                    div { role: "status", Callout { variant: CalloutVariant::Warning, "Mechanical settings are unavailable while {board} is configured. Switch to that board to edit its stack." } }
                }
            };
        }
        return rsx! {
            section { class: "od-panel-section", aria_label: "Mechanical stack settings",
                SectionHeading { title: "Construction".to_owned() }
                {banner}
                if let Some(preview) = source.preview {
                    StackupPreview { configuration: preview, assembly: None }
                    p { class: "od-hint", "Suggested stack from this board and its switch profiles. Configure to save these settings." }
                }
                if source.mechanical_state == MechanicalState::Disabled {
                    Button { variant: ButtonVariant::Secondary, class: "justify-self-start", disabled: !editable, onclick: move |_| send.send(MechanicalSettingsPatch::Enable), "Configure mechanical stack" }
                } else {
                    Callout { "Place a component or add a board outline to build the case." }
                }
            }
        };
    };

    let mut selected_layer = case_selection
        .map(|selection| selection.layer_id(&status.identity.scope))
        .unwrap_or_default();
    let selectable = scene.layers.iter().any(|layer| layer.id == selected_layer)
        || is_gasket_layer(&selected_layer, &scene.gasket_supports, |support| {
            &support.id
        });
    if !selectable {
        selected_layer.clear();
    }

    // A selected layer or gasket support narrows the inspector to its own measurements.
    if let Some(layer) = scene
        .layers
        .iter()
        .find(|layer| layer.id == selected_layer)
        .filter(|layer| !layer.editable_fields.is_empty())
    {
        return rsx! {
            ContextualLayerInspector {
                configuration: config,
                layer: layer.clone(),
                editable,
                banner,
                findings: scene.findings.clone(),
                send,
                on_select_layer: state.on_select_layer,
                on_show_finding,
            }
        };
    }
    if let Some(id) = gasket_support_id(&selected_layer)
        && let Some(support) = scene
            .gasket_supports
            .iter()
            .find(|support| support.id == id)
    {
        return rsx! {
            GasketSupportInspector {
                support: support.clone(),
                supports: scene.gasket_supports.clone(),
                editable,
                banner,
                findings: scene.findings.clone(),
                send,
                on_select_layer: state.on_select_layer,
                on_show_finding,
            }
        };
    }

    let counterpart = source.pair_counterpart.clone();
    let unsaved_pcb_holes = scene.findings.iter().any(|finding| {
        finding
            .id
            .starts_with(MechanicalAssembly::UNSAVED_PCB_HOLES)
    });
    let closure_init_available = !unsaved_pcb_holes
        && config.closure_mounts.is_none()
        && config.mount != MechanicalMount::Gasket
        && !scene.suggested_mounts.is_empty();
    rsx! {
        div { class: "grid min-w-0 gap-3.5 [&_h3]:m-0 [&_p]:m-0", aria_label: "Mechanical stack settings",
            DiagnosticsSection {
                findings: scene.findings,
                quick_fixes: scene.quick_fixes,
                unsaved_pcb_holes,
                hole_loaded: source.hole_loaded,
                editable,
                send,
                on_show_finding,
            }
            ConstructionSection {
                config: config.clone(),
                source: source.clone(),
                owner: status.identity,
                extract_profile: state.extract_profile,
                banner,
                editable,
                send,
            }
            DimensionsSection { config: config.clone(), editable, send }
            section { class: "od-panel-section", "aria-label": "Resolved stack height",
                SectionHeading {
                    title: "Resolved stack height".to_owned(),
                    badge: format!("{} layers", scene.layers.len()),
                }
                ResolvedStack { layers: scene.layers.clone(), selected: selected_layer, on_select_layer: state.on_select_layer }
                boardstudio_web_ui_shared::inspector_primitives::DisclosureCard {
                    title: "Stackup diagram".to_owned(),
                    default_open: false,
                    StackupPreview { configuration: config.clone(), assembly: scene.assembly.clone() }
                }

            }

            OpeningsHardwareSection {
                config: config.clone(),
                auto_ports: source.auto_ports,
                mechanical_state: source.mechanical_state,
                hole_loaded: source.hole_loaded,
                closure_init_available,
                suggested: scene.suggested_mounts,
                suggested_suspension_mounts: scene.suggested_suspension_mounts,
                gasket_supports: scene.gasket_supports,
                fit_parts: scene.fit_parts,
                fit_parts_resolved: scene.fit_parts_resolved,
                hardware_mounts: scene.hardware_mounts,
                on_select_layer: state.on_select_layer,
                wireless_battery,
                editable,
                send,
            }
            section { class: "od-panel-section", "aria-label": "Manufacturing overrides",
                boardstudio_web_ui_shared::inspector_primitives::DisclosureCard {
                    title: "Manufacturing overrides".to_owned(),
                    default_open: false,
                    ManufacturingSection { targets: source.process_targets.clone(), stabilizers: source.stabilizer_fits.clone(), editable, send }
                }
            }

            section { class: "od-panel-section", "aria-label": "Configuration management",
                SectionHeading { title: "Configuration management".to_owned() }
                Button { variant: ButtonVariant::Secondary, class: "justify-self-start", disabled: !editable, onclick: move |_| send.send(MechanicalSettingsPatch::Disable),
                    if counterpart.is_some() { "Unlink and disable this half" } else { "Disable mechanical stack" } }
                if let Some(counterpart) = counterpart {
                    p { class: "od-hint", "This half is linked with {counterpart}. Disabling removes that link and disables only this half's mechanical stack; the other half keeps its geometry and settings." }
                    PairMemberRemoval { counterpart, editable, send }
                }
            }
        }
    }
}

#[component]
fn SettingsBanner(
    disabled: Option<String>,
    feedback: Signal<Rc<[MechanicalSettingsFeedback]>>,
    hole_error: Option<String>,
    retry_hole: EventHandler<()>,
    hole_loaded: bool,
    editable: bool,
    send: Sender,
) -> Element {
    let feedback_entries = feedback.read().clone();
    let failure = feedback_entries
        .iter()
        .rev()
        .find(|entry| entry.state == MechanicalSettingsFeedbackState::Failed)
        .and_then(|entry| entry.message.clone());
    let failed_init = feedback_entries.iter().any(|entry| {
        entry.field_id == "InitializeClosures"
            && entry.state == MechanicalSettingsFeedbackState::Failed
    });
    rsx! {
        if let Some(reason) = disabled { div { role: "status", Callout { "{reason}" } } }
        if let Some(message) = failure { Alert { variant: AlertVariant::Destructive, "{message}" } }
        if let Some(error) = hole_error.as_ref() {
            Callout { variant: CalloutVariant::Warning, "Saving closure locations requires the mounting-hole definition. {error}" }
            Button { variant: ButtonVariant::Secondary, class: "justify-self-start", onclick: move |_| retry_hole.call(()), "Retry loading mounting hole" }
        } else if failed_init {
            Button { variant: ButtonVariant::Secondary, class: "justify-self-start", disabled: !editable || !hole_loaded, onclick: move |_| send.send(MechanicalSettingsPatch::InitializeClosures), "Retry mounting locations" }
        }
    }
}

#[component]
fn DiagnosticsSection(
    findings: Rc<[Finding]>,
    quick_fixes: Rc<[DfmQuickFix]>,
    unsaved_pcb_holes: bool,
    hole_loaded: bool,
    editable: bool,
    send: Sender,
    on_show_finding: EventHandler<String>,
) -> Element {
    let (dfm_findings, other_findings): (Vec<_>, Vec<_>) = findings
        .iter()
        .cloned()
        .partition(|finding| finding.id.starts_with("mechanical:dfm:"));
    rsx! {
        section { class: "od-panel-section", "aria-label": "Mechanical diagnostics",
            if findings.is_empty() {
                boardstudio_web_ui_shared::inspector_primitives::DisclosureCard {
                    title: "Mechanical diagnostics".to_owned(),
                    Callout { "No current mechanical findings." }
                }
            } else {
                SectionHeading {
                    title: "Mechanical diagnostics".to_owned(),
                    badge: findings.len().to_string(),
                }
                {finding_list(&other_findings, on_show_finding, false)}
                if unsaved_pcb_holes {
                    Button { variant: ButtonVariant::Secondary, disabled: !editable || !hole_loaded,
                        onclick: move |_| send.send(MechanicalSettingsPatch::InitializeClosures), "Save mounting holes to PCB" }
                }
                if !dfm_findings.is_empty() {
                    ManufacturingFindings { findings: dfm_findings, quick_fixes: quick_fixes, editable, send, on_show_finding }
                }
            }
        }
    }
}

#[component]
fn ConstructionSection(
    config: Rc<MechanicalConfiguration>,
    source: Source,
    owner: ScopedOwner,
    extract_profile: Option<MechanicalProfileExtractionPort>,
    banner: Element,
    editable: bool,
    send: Sender,
) -> Element {
    let scope = &owner.scope;
    rsx! {
        section { class: "od-panel-section", "aria-label": "Construction",
            SectionHeading { title: "Construction".to_owned() }
            {banner}
            if source.mechanical_state == MechanicalState::Auto {
                Callout { "Auto-generated defaults · edits save to project" }
            }
            Fields { editable,
                SelectField::<PlateMethod> { label: "Plate method", value: config.method.clone(), options: method_options(), on_commit: move |v| send.send(MechanicalSettingsPatch::SetMethod(v)) }
                SelectField::<MechanicalMount> { label: "Mount style", value: config.mount.clone(), options: mount_options(), on_commit: move |v| send.send(MechanicalSettingsPatch::SetMount(v)) }
                SelectField::<MechanicalBottomStyle> { label: "Bottom construction", value: config.bottom_style.clone().unwrap_or(MechanicalBottomStyle::Shell), disabled: config.mount == MechanicalMount::Gasket,
                    options: vec![(MechanicalBottomStyle::Shell, "Tray shell".into()), (MechanicalBottomStyle::Sheet, "Flat sheet".into())],
                    on_commit: move |v| send.send(MechanicalSettingsPatch::SetBottomStyle(v)) }
                if config.bottom_style == Some(MechanicalBottomStyle::Sheet) {
                    ToggleField { label: "Add middle frame", checked: config.middle_frame.unwrap_or(false), on_commit: move |v| send.send(MechanicalSettingsPatch::SetMiddleFrame(v)) }
                }
                ToggleField { label: "Integrate plate frame into case", checked: config.integrated_plate_frame,
                    disabled_reason: (config.mount == MechanicalMount::Gasket).then(|| "Not available for a gasket mount.".to_owned()),
                    on_commit: move |v| send.send(MechanicalSettingsPatch::SetIntegratedPlateFrame(v)) }
                architecture::ArchitectureSection { architecture: config.architecture.clone(), tray_profile: config.tray_profile, tray_rim_height: config.tray_rim_height, send }
            }
            boardstudio_web_ui_shared::inspector_primitives::DisclosureCard {
                title: "Linked halves".to_owned(),
                default_open: false,
                div { "data-case-finding": "pair", tabindex: "-1",
                    if let Some(features) = source.pair_features.clone().filter(|features| !features.is_empty()) {
                        PairRowControls { key: "{scope.session_epoch.0}:{scope.board_id}:{scope.instance_id:?}", features, editable, send }
                    } else if let Some(options) = source.pair_link_options.clone().filter(|options| !options.is_empty()) {
                        PairLinkControls { key: "{scope.session_epoch.0}:{scope.board_id}:{scope.instance_id:?}", options, editable, port: source.pair_port.clone(), snapshot: owner.token.0, send }
                    } else if scope.instance_id.is_none() || source.pair_features.is_some() || source.pair_link_options.is_some() {
                        p { class: "od-hint", "This half has no mirror pair or link candidates." }
                    } else {
                        p { role: "status", "Loading linked halves." }
                    }
                }
            }
            boardstudio_web_ui_shared::inspector_primitives::DisclosureCard {
                title: "Switch fit profiles".to_owned(),
                default_open: false,
                div { "data-case-finding": "profile", tabindex: "-1",
                    ProfileSection { profiles: source.profiles.clone(), targets: source.profile_targets.clone(), extract: extract_profile, plate_thickness: config.plate_thickness, plate_to_pcb: config.plate_to_pcb, editable, send }
                }
            }
            attachments::AttachmentsSection {
                attachments: config.attachments.clone(),
                port_options: attachment_port_options(
                    &source.auto_ports,
                    config.attachments.daughterboard.as_ref().map(|spec| spec.id.as_str()),
                ),
                editable,
                send,
            }
            exterior_profile::ExteriorProfileSection {
                profile: config.exterior_profile.clone(),
                editable,
                send,
            }
            if !source.part_mounting.is_empty() {
                part_mounting::PartMountingSection {
                    rows: source.part_mounting.clone(),
                    editable,
                    send,
                }
            }

        }
    }
}

#[component]
fn DimensionsSection(config: Rc<MechanicalConfiguration>, editable: bool, send: Sender) -> Element {
    let plate_gap = config.plate_to_pcb;
    let plate_foam_on = config.plate_foam_thickness > 0.0;
    let bottom_foam_on = config.bottom_foam_thickness > 0.0;
    rsx! {
        section { class: "od-panel-section", "aria-label": "Dimensions & clearances",
            SectionHeading { title: "Dimensions & clearances".to_owned() }
            Fields { editable,
                div { class: "od-field-row",
                    {dimension("Plate thickness", MechanicalDimension::PlateThickness, config.plate_thickness, move |value| send.send(MechanicalSettingsPatch::SetDimension { field: MechanicalDimension::PlateThickness, value }))}
                    {dimension("Wall thickness", MechanicalDimension::WallThickness, config.wall_thickness, move |value| send.send(MechanicalSettingsPatch::SetDimension { field: MechanicalDimension::WallThickness, value }))}
                }
                div { class: "od-field-row",
                    {dimension("Clearance", MechanicalDimension::Clearance, config.clearance, move |value| send.send(MechanicalSettingsPatch::SetDimension { field: MechanicalDimension::Clearance, value }))}
                    {dimension("Bottom thickness", MechanicalDimension::BottomThickness, config.bottom_thickness, move |value| send.send(MechanicalSettingsPatch::SetDimension { field: MechanicalDimension::BottomThickness, value }))}
                }
                boardstudio_web_ui_shared::inspector_primitives::DisclosureCard {
                    title: "Foam, PCB & opening allowances".to_owned(),
                    default_open: false,
                    {
                        let is_sandwich = matches!(
                            config.architecture,
                            Some(boardstudio_model::model::EnclosureArchitecture::Sandwich { .. })
                        );
                        let is_plateless = matches!(
                            config.architecture,
                            Some(boardstudio_model::model::EnclosureArchitecture::Gasket {
                                plate_mode: boardstudio_model::model::PlateMode::Plateless,
                                ..
                            })
                        );
                        let plate_foam_disabled_reason = if is_sandwich {
                            Some("Foam layers are not generated for stacked sandwich cases.".to_owned())
                        } else if is_plateless {
                            Some("Plate foam is omitted in plateless builds.".to_owned())
                        } else {
                            None
                        };
                        let bottom_foam_disabled_reason = is_sandwich
                            .then(|| "Foam layers are not generated for stacked sandwich cases.".to_owned());
                        rsx! {
                            ToggleField {
                                label: "Plate foam",
                                checked: plate_foam_on && plate_foam_disabled_reason.is_none(),
                                disabled_reason: plate_foam_disabled_reason.clone(),
                                on_commit: move |enabled| send.send(plate_foam_toggle_patch(enabled, plate_gap))
                            }
                            if plate_foam_on && plate_foam_disabled_reason.is_none() {
                                {dimension("Plate foam thickness", MechanicalDimension::PlateFoamThickness, config.plate_foam_thickness, move |value| send.send(MechanicalSettingsPatch::SetDimension { field: MechanicalDimension::PlateFoamThickness, value }))}
                            }
                            ToggleField {
                                label: "Bottom foam",
                                checked: bottom_foam_on && bottom_foam_disabled_reason.is_none(),
                                disabled_reason: bottom_foam_disabled_reason.clone(),
                                on_commit: move |enabled| send.send(bottom_foam_toggle_patch(enabled))
                            }
                            if bottom_foam_on && bottom_foam_disabled_reason.is_none() {
                                {dimension("Bottom foam thickness", MechanicalDimension::BottomFoamThickness, config.bottom_foam_thickness, move |value| send.send(MechanicalSettingsPatch::SetDimension { field: MechanicalDimension::BottomFoamThickness, value }))}
                            }
                        }
                    }
                    div { class: "od-field-row",
                        {dimension("PCB thickness", MechanicalDimension::PcbThickness, config.pcb_thickness, move |value| send.send(MechanicalSettingsPatch::SetDimension { field: MechanicalDimension::PcbThickness, value }))}
                        {dimension("Opening allowance", MechanicalDimension::OpeningAllowance, config.opening_allowance.unwrap_or(0.0), move |value| send.send(MechanicalSettingsPatch::SetDimension { field: MechanicalDimension::OpeningAllowance, value }))}
                    }
                }
            }
        }
    }
}

#[component]
fn OpeningsHardwareSection(
    config: Rc<MechanicalConfiguration>,
    auto_ports: Rc<[AutoPortRow]>,
    mechanical_state: MechanicalState,
    hole_loaded: bool,
    closure_init_available: bool,
    suggested: Rc<[Mount]>,
    suggested_suspension_mounts: Rc<[Mount]>,
    gasket_supports: Rc<[MechanicalGasketSupportRow]>,
    fit_parts: Rc<[MechanicalFitPart]>,
    fit_parts_resolved: bool,
    hardware_mounts: Rc<[MechanicalMountChoice]>,
    on_select_layer: EventHandler<String>,
    wireless_battery: Option<String>,
    editable: bool,
    send: Sender,
) -> Element {
    let openings = config.openings.as_deref().unwrap_or_default();
    rsx! {
        section { class: "od-panel-section", "aria-label": "Openings & hardware",
            SectionHeading { title: "Openings & hardware".to_owned() }
            boardstudio_web_ui_shared::inspector_primitives::DisclosureCard {
                title: "Battery".to_owned(),
                badge: config.battery.is_some().then(|| "Enabled".to_owned()),
                default_open: false,
                div { "data-case-finding": "battery", tabindex: "-1",
                    Fields { editable,
                        ToggleField { label: "Include a battery envelope", checked: config.battery.is_some(), disabled_reason: wireless_battery, on_commit: move |v| send.send(MechanicalSettingsPatch::SetBatteryEnabled(v)) }
                        if let Some(battery) = config.battery.clone() {
                            for (label, field, value) in [
                                ("Width", MechanicalDimension::BatteryWidth, battery.size.x),
                                ("Depth", MechanicalDimension::BatteryDepth, battery.size.y),
                                ("Height", MechanicalDimension::BatteryHeight, battery.size.z),
                                ("Cable width", MechanicalDimension::BatteryCableWidth, battery.cable_width.unwrap_or(2.0)),
                                ("Position X", MechanicalDimension::BatteryPositionX, battery.at.x),
                                ("Position Y", MechanicalDimension::BatteryPositionY, battery.at.y),
                                ("Cable exit X", MechanicalDimension::BatteryCableExitX, battery.cable_exit.x),
                                ("Cable exit Y", MechanicalDimension::BatteryCableExitY, battery.cable_exit.y),
                            ] {
                                {dimension(label, field, value, move |value| send.send(MechanicalSettingsPatch::SetDimension { field, value }))}
                            }
                        }
                    }
                }
            }
            boardstudio_web_ui_shared::inspector_primitives::DisclosureCard {
                title: "Case openings".to_owned(),
                badge: (!openings.is_empty()).then(|| openings.len().to_string()),
                default_open: false,
                div { "data-case-finding": "opening", tabindex: "-1",
                    Fields { editable,
                        if !auto_ports.is_empty() {
                            h4 { "Automatic port openings" }
                            p { class: "od-hint", "Enabled openings are generated where the port can reach the case wall with clearance." }
                            for port in auto_ports.iter().cloned() {
                                ToggleField { key: "{port.part_id}", label: port.label, checked: port.enabled,
                                    on_commit: move |enabled| send.send(MechanicalSettingsPatch::SetAutoPortEnabled { part_id: port.part_id.clone(), enabled }) }
                            }
                        }
                        Button { variant: ButtonVariant::Secondary, onclick: move |_| send.send(MechanicalSettingsPatch::AddOpening), "Add volume" }
                        for (index, opening) in openings.iter().enumerate() {
                            fieldset { key: "{opening.id}", class: "grid gap-2 rounded-md border border-border p-2.5",
                                legend { "Volume {index + 1}" }
                                for (label, field, value) in [("Bottom Z", MechanicalDimension::OpeningBottomZ, opening.z), ("Height", MechanicalDimension::OpeningHeight, opening.height)] {
                                    {dimension(label, field, value, { let id = opening.id.clone(); move |value| send.send(MechanicalSettingsPatch::SetOpeningDimension { opening_id: id.clone(), vertex_id: None, field, value }) })}
                                }
                                for (point, vertex) in opening.vertices.iter().cloned().enumerate() {
                                    div { key: "{vertex.id}", class: "grid gap-1",
                                        span { "Vertex {point + 1}" }
                                        for (label, field, value) in [("X", MechanicalDimension::OpeningPointX, vertex.point.x), ("Y", MechanicalDimension::OpeningPointY, vertex.point.y)] {
                                            {dimension(label, field, value, { let (id, vertex_id) = (opening.id.clone(), vertex.id.clone()); move |value| send.send(MechanicalSettingsPatch::SetOpeningDimension { opening_id: id.clone(), vertex_id: Some(vertex_id.clone()), field, value }) })}
                                        }
                                        Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm, disabled: opening.vertices.len() <= 3, aria_label: "Remove access opening {index + 1} vertex {point + 1}",
                                            onclick: { let (id, vertex_id) = (opening.id.clone(), vertex.id.clone()); move |_| send.send(MechanicalSettingsPatch::RemoveOpeningVertex { opening_id: id.clone(), vertex_id: vertex_id.clone() }) }, "Remove vertex" }
                                    }
                                }
                                if opening.vertices.len() < 3 { Alert { variant: AlertVariant::Destructive, "An opening footprint needs at least three vertices." } }
                                Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm, aria_label: "Add vertex to volume {index + 1}",
                                    onclick: { let id = opening.id.clone(); move |_| send.send(MechanicalSettingsPatch::AddOpeningVertex { opening_id: id.clone() }) }, "Add vertex" }
                                Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm, aria_label: "Remove volume {index + 1}",
                                    onclick: { let id = opening.id.clone(); move |_| send.send(MechanicalSettingsPatch::RemoveOpening { opening_id: id.clone() }) }, "Remove" }
                            }
                        }
                    }
                }
            }
            if config.mount != MechanicalMount::Gasket {
                MountSection {
                    collection: MechanicalMountCollection::Suspension,
                    label: "Suspension mounts",
                    mounts: if config.mounts.is_empty()
                        && mechanical_state == MechanicalState::Auto
                    {
                        suggested_suspension_mounts.to_vec()
                    } else {
                        config.mounts.clone()
                    },
                    allow_add: true,
                    editable,
                    send,
                }
            }
            if closure_init_available {
                Button { variant: ButtonVariant::Secondary, disabled: !editable || !hole_loaded,
                    onclick: move |_| send.send(MechanicalSettingsPatch::InitializeClosures), "Save automatic closure locations" }
            }
            MountSection { collection: MechanicalMountCollection::Closure, label: "Closure screws", mounts: config.closure_mounts.clone().unwrap_or_default(), allow_add: config.internal_gasket.is_none(), editable, send }
            boardstudio_web_ui_shared::inspector_primitives::DisclosureCard {
                title: "Suggested mount locations".to_owned(),
                badge: (!suggested.is_empty()).then(|| suggested.len().to_string()),
                default_open: false,
                Fields { editable,
                    if suggested.is_empty() {
                        p { class: "od-hint", "Resolve the current geometry to see clearance-tested mounting locations." }
                    } else {
                        for (index, mount) in suggested.iter().enumerate() { span { key: "{mount.id}", class: "text-xs tabular-nums", "{index + 1}: X {mount.at.x:.1}, Y {mount.at.y:.1} mm" } }
                        if config.internal_gasket.is_some() {
                            Button { variant: ButtonVariant::Secondary, onclick: { let mounts = suggested.to_vec(); move |_| send.send(MechanicalSettingsPatch::AdoptClosurePositions(mounts.clone())) }, "Adopt closure positions" }
                        } else {
                            Button { variant: ButtonVariant::Secondary, onclick: { let mounts = suggested.to_vec(); move |_| send.send(MechanicalSettingsPatch::SetMountCollection { collection: MechanicalMountCollection::Suspension, mounts: mounts.clone() }) }, "Adopt suggested mounts" }
                            Button { variant: ButtonVariant::Secondary, onclick: { let mounts = suggested.to_vec(); move |_| send.send(MechanicalSettingsPatch::AddSuggestedClosureMounts(mounts.clone())) }, "Add suggested closure screws" }
                        }
                    }
                }
            }
            if config.mount == MechanicalMount::Gasket && config.internal_gasket.is_some() {
                boardstudio_web_ui_shared::inspector_primitives::DisclosureCard {
                    title: "Gasket supports".to_owned(),
                    badge: gasket_supports.len().to_string(),
                    default_open: false,
                    Fields { editable,
                        Button { variant: ButtonVariant::Secondary, onclick: move |_| send.send(MechanicalSettingsPatch::ResetGasketPlacement), "Reset gasket placement" }
                        p { class: "od-hint", "Reset releases manually positioned supports. Closure positions stay fixed." }
                        for (index, support) in gasket_supports.iter().enumerate() {
                            Button { key: "{support.id}", variant: ButtonVariant::Ghost, class: "justify-start",
                                onclick: { let layer = format!("gasket:{}:lower", support.id); move |_| on_select_layer.call(layer.clone()) }, "Gasket {index + 1}" }
                        }
                    }
                }
            }
            if let Some(internal) = config.internal_gasket.as_ref() {
                ClosureHardwareSection { hardware: internal.hardware.clone(), editable, send }
            }
            HardwareAndFitsSection {
                configuration: config.clone(),
                fit_parts: fit_parts,
                fit_parts_resolved: fit_parts_resolved,
                hardware_mounts: hardware_mounts,
                editable,
                send,
            }
        }
    }
}

#[component]
fn ManufacturingFindings(
    findings: Vec<Finding>,
    quick_fixes: Rc<[DfmQuickFix]>,
    editable: bool,
    send: Sender,
    on_show_finding: EventHandler<String>,
) -> Element {
    rsx! {
        InspectorSection { title: "Manufacturing DFM", default_open: true, badge: findings.len().to_string(),
            for finding in findings {
                div { key: "{finding.id}", class: "grid gap-1",
                    FindingCard {
                        title: format!("{:?}", finding.severity),
                        message: finding.message.clone(),
                        is_error: finding.severity == Severity::Error,
                    }
                    for fix in dfm_quick_fixes_for_finding(&quick_fixes, &finding.id) {
                        Button { variant: ButtonVariant::Secondary, size: ButtonSize::Sm, disabled: !editable,
                            onclick: { let (field, value) = (fix.field, fix.value); move |_| send.send(MechanicalSettingsPatch::SetDimension { field, value }) },
                            "{fix.label}" }
                    }
                    Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm,
                        onclick: move |_| on_show_finding.call(finding.id.clone()), "Show affected layer" }
                }
            }
        }
    }
}

#[component]
fn MountSection(
    collection: MechanicalMountCollection,
    label: &'static str,
    mounts: Vec<Mount>,
    allow_add: bool,
    editable: bool,
    send: Sender,
) -> Element {
    rsx! {
        InspectorSection { title: label, default_open: false, badge: mounts.len().to_string(),
            Fields { editable,
                if mounts.is_empty() { Callout { "No {label.to_lowercase()} configured." } }
                for (index, mount) in mounts.into_iter().enumerate() {
                    fieldset { key: "{mount.id}", class: "grid gap-2 rounded-md border border-border p-2.5",
                        legend { "{mount_label(&mount.kind)} {index + 1}" }
                        SelectField::<MountKind> { label: "Mount type", value: mount.kind.clone(),
                            options: vec![(MountKind::Hole, "Hole".into()), (MountKind::Boss, "Boss".into())],
                            on_commit: { let id = mount.id.clone(); move |kind| send.send(MechanicalSettingsPatch::SetMountKind { collection, mount_id: id.clone(), kind }) } }
                        for (label, field, value, show) in [
                            ("Position X", MechanicalDimension::MountPositionX, mount.at.x, true),
                            ("Position Y", MechanicalDimension::MountPositionY, mount.at.y, true),
                            ("Hole diameter", MechanicalDimension::MountHoleDiameter, mount.hole_diameter, true),
                            ("Boss diameter", MechanicalDimension::MountBossDiameter, mount.boss_diameter.unwrap_or(5.0), true),
                            ("Boss height", MechanicalDimension::MountBossHeight, mount.height.unwrap_or(5.0), mount.kind == MountKind::Boss),
                        ] {
                            if show { {dimension(label, field, value, { let id = mount.id.clone(); move |value| send.send(MechanicalSettingsPatch::SetMountDimension { collection, mount_id: id.clone(), field, value }) })} }
                        }
                        Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm, aria_label: "Remove mount {index + 1}",
                            onclick: { let id = mount.id.clone(); move |_| send.send(MechanicalSettingsPatch::RemoveMount { collection, mount_id: id.clone() }) }, "Remove" }
                    }
                }
                if allow_add { Button { variant: ButtonVariant::Secondary, onclick: move |_| send.send(MechanicalSettingsPatch::AddMount { collection }), "Add {label.trim_end_matches('s').to_lowercase()}" } }
            }
        }
    }
}

#[cfg(test)]
mod tests;
