//! Physical assembly setup and accepted project edits.
mod reassignment_owner;

use crate::{physical_setup::SetupIntent, runtime::Runtime, selection::SelectionAdapter};
use boardstudio_application::{AcceptedSnapshot, EditResolver, OperationId, Resolution, Scope};
use boardstudio_model::model::{EditOperation, HardwareTopology, HardwareTransport, ProjectDoc};
use boardstudio_web_catalogue::physical_setup::PreparedSetup;
use boardstudio_web_ui_model::{
    ScopedOwner, instance_selection,
    setup_guide::{SetupGuidePreferencesSignal, SetupGuideStage},
};
use boardstudio_web_ui_shared::{
    canvas_surface::CanvasGestureHost, workbench_actions::WorkbenchActions,
};
use dioxus::prelude::*;
use reassignment_owner::expected_case_reassignment_owner;
pub use reassignment_owner::{OwnerContext, PhysicalSetupOwner};
use std::rc::Rc;

pub use boardstudio_web_ui_model::physical_setup::{
    CaseBoardProjection, CaseInstanceProjection, PhysicalSetupHandle, PhysicalSetupIntent,
    PhysicalSetupProjection,
};
pub use controller::ProjectSetupControls;

type CurrentOwner = Rc<dyn Fn(&PhysicalSetupOwner, bool) -> bool>;

#[derive(Clone)]
struct OwnerActivity {
    project_active: Rc<dyn Fn() -> bool>,
    is_current: CurrentOwner,
}

impl OwnerActivity {
    fn matches(&self, owner: &PhysicalSetupOwner, strict: bool) -> bool {
        (owner.context != OwnerContext::ProjectGuide || (self.project_active)())
            && (self.is_current)(owner, strict)
    }
}

#[derive(Clone)]
struct OperationFeedback {
    operation_id: OperationId,
    owner: PhysicalSetupOwner,
    message: String,
}

/// Provide the project-scoped [`PhysicalSetupHandle`] in Dioxus context and
/// reconcile physical instance selection with accepted session scope.
pub fn use_physical_setup_provider() -> PhysicalSetupHandle {
    let app = boardstudio_web_ui_model::store::use_app_store();
    let runtime = app.runtime();
    let adapter = try_use_context::<SelectionAdapter>();
    let gesture_host = try_use_context::<CanvasGestureHost>();
    let guide_preferences = try_use_context::<SetupGuidePreferencesSignal>().map(|slot| slot.0);
    let instance_selection = app.instance_selection;
    let workspace = app.workspace;

    let mut feedback = use_signal(|| None::<OperationFeedback>);
    let mut busy = use_signal(|| None::<OperationId>);

    // Read guide state at every admission: an async operation may outlive the
    // rendered guide stage or switch to a different accepted project.
    let project_setup_active: Rc<dyn Fn() -> bool> = Rc::new({
        let runtime = runtime.clone();
        move || {
            let model = runtime.model();
            let Some(project_id) = model
                .accepted
                .as_ref()
                .map(|snapshot| snapshot.document.id.as_str())
            else {
                return false;
            };
            guide_preferences.is_some_and(|prefs| {
                prefs.peek().as_ref().is_some_and(|preferences| {
                    preferences.open
                        && preferences.current_stage == SetupGuideStage::Project
                        && preferences.project_id == project_id
                })
            })
        }
    });

    let is_current_owner: CurrentOwner = Rc::new({
        let runtime = runtime.clone();
        let project_setup_active = project_setup_active.clone();
        let adapter = adapter.clone();
        move |identity: &PhysicalSetupOwner, strict: bool| {
            let model = runtime.model();
            let Some(accepted) = model.accepted.as_ref() else {
                return false;
            };
            let owner = &identity.owner;
            let accepted_transition_current =
                identity.scope_transition.as_ref().is_none_or(|expected| {
                    identity.context == OwnerContext::CaseInspector
                        && !strict
                        && expected.matches_current(
                            adapter
                                .as_ref()
                                .and_then(SelectionAdapter::scope_transition)
                                .as_ref(),
                            Some(accepted.token),
                        )
                        && runtime.scope() == expected.next_scope
                });
            let current_workspace = *workspace.peek();
            let context_current = match identity.context {
                OwnerContext::ProjectGuide => {
                    project_setup_active()
                        && model.active_board_id == owner.scope.board_id
                        && (!strict
                            || model.active_instance_id.as_deref()
                                == owner.scope.instance_id.as_deref())
                }
                OwnerContext::CaseInspector => identity.case_context_is_current(
                    current_workspace,
                    runtime.scope().as_ref(),
                    strict,
                ),
            };
            accepted_transition_current
                && context_current
                && runtime.scope_epoch() == owner.scope.scope_epoch
                && accepted.session_epoch == owner.scope.session_epoch
                && accepted.document.id == owner.scope.document_id
                && (!strict
                    || (accepted.token == owner.token
                        && accepted.document.revision == owner.revision
                        && (identity.context != OwnerContext::CaseInspector
                            || instance_selection.is_current(&model))))
        }
    });

    let activity = OwnerActivity {
        project_active: project_setup_active,
        is_current: is_current_owner,
    };

    let projection = use_memo({
        let runtime = runtime.clone();
        let activity = activity.clone();
        move || {
            let document = (app.document)();
            let _ = app.scope.read();
            let _ = app.snapshot_meta.read();
            let _ = app.durability.read();
            let _ = app.lifecycle.read();
            let _ = (app.has_gesture)();
            let _ = (app.is_previewing)();
            let _ = (app.workspace)();
            let _ = app.instance_selection.0.read();
            if let Some(prefs) = guide_preferences {
                let _ = prefs.read();
            }
            let case_owner = current_source(&runtime, OwnerContext::CaseInspector)
                .map(|(_, _, _, owner)| owner)
                .filter(|owner| activity.matches(owner, true));
            let pending = busy();
            let current_feedback = feedback();
            let visible_feedback = |context| {
                current_feedback
                    .as_ref()
                    .filter(|value| {
                        value.owner.context == context
                            && activity.matches(&value.owner, false)
                            && pending.is_none_or(|id| id == value.operation_id)
                    })
                    .map(|value| value.message.clone())
            };
            project_setup(
                document.as_ref().map(|doc| &*doc.0),
                case_owner.as_ref(),
                visible_feedback(OwnerContext::CaseInspector),
                visible_feedback(OwnerContext::ProjectGuide),
                pending.is_some(),
            )
        }
    });

    use_effect({
        let runtime = runtime.clone();
        let adapter = adapter.clone();
        let gesture_host = gesture_host.clone();
        move || {
            let _ = (app.durability)();
            let _ = (app.lifecycle)();
            let meta = (app.snapshot_meta)();
            let scope = (app.scope)();
            let _ = (app.has_gesture)();
            let _ = (app.is_previewing)();
            if let Some(host) = &gesture_host {
                let _ = (host.version)();
            }
            let is_busy = busy.read().is_some();
            let preference = instance_selection.0.read().clone();
            let (Some(scope), Some(meta)) = (scope, meta) else {
                return;
            };
            let model = runtime.model();
            if runtime.scope().as_ref() != Some(&scope)
                || !instance_selection::can_reconcile(&model)
                || is_busy
                || gesture_host
                    .as_ref()
                    .is_some_and(|host| (host.has_active_pan_or_drag)())
            {
                return;
            }
            let Some(snapshot) = model.accepted.as_ref() else {
                return;
            };
            if snapshot.token != meta.token || snapshot.document.revision != meta.revision {
                return;
            }
            let instance_id = instance_selection::resolve(
                &snapshot.document,
                snapshot.session_epoch,
                &scope.board_id,
                preference.as_ref(),
            )
            .map(str::to_owned);
            if instance_id != scope.instance_id {
                let board_id = scope.board_id.clone();
                navigate_scoped(
                    &runtime,
                    adapter.as_ref(),
                    gesture_host.as_ref(),
                    scope,
                    board_id,
                    instance_id,
                );
            }
        }
    });

    let on_intent = use_callback({
        let runtime = runtime.clone();
        let activity = activity.clone();
        move |intent: PhysicalSetupIntent| {
            if busy.peek().is_some() {
                return;
            }
            let context = match intent {
                PhysicalSetupIntent::CaseTransport(_)
                | PhysicalSetupIntent::CasePcbDesign(_)
                | PhysicalSetupIntent::CaseFlip(_) => OwnerContext::CaseInspector,
                _ => OwnerContext::ProjectGuide,
            };
            let Some((accepted, _board_id, _selected_instance_id, identity)) =
                current_source(&runtime, context)
            else {
                return;
            };
            if !activity.matches(&identity, true) {
                return;
            }
            let seed = runtime.operation().0;
            let setup_intent = setup_intent(&accepted.document, &identity, &intent, seed);
            let preparation = setup_intent.map(|intent| {
                let document = (*accepted.document).clone();
                async move {
                    boardstudio_web_catalogue::bundled::prepare_physical_setup_resources(
                        document, intent,
                    )
                    .await
                }
            });
            let runtime = runtime.clone();
            let activity = activity.clone();
            busy.set(Some(OperationId(seed)));
            feedback.set(None);
            spawn(async move {
                let prepared = match preparation {
                    Some(future) => future.await,
                    None => Ok(PreparedSetup {
                        mounting_hole: None,
                    }),
                };
                busy.set(None);
                if !activity.matches(&identity, false) {
                    return;
                }
                match runtime.commit(
                    "physical-setup",
                    setup_resolver(identity.clone(), intent.clone(), seed, prepared),
                ) {
                    Ok(accepted) => navigate_after_setup(
                        &runtime,
                        &accepted,
                        &identity,
                        &intent,
                        instance_selection,
                        &activity,
                    ),
                    Err(message) if activity.matches(&identity, false) => {
                        feedback.set(Some(OperationFeedback {
                            operation_id: OperationId(seed),
                            owner: identity,
                            message,
                        }));
                    }
                    Err(_) => {}
                }
            });
        }
    });

    let handle = PhysicalSetupHandle {
        projection,
        busy,
        on_intent,
    };
    use_context_provider(|| handle);
    handle
}

/// Scope-guarded board switch handler for Case's "Show configured board" action.
pub fn use_show_configured_board() -> EventHandler<String> {
    let app = boardstudio_web_ui_model::store::use_app_store();
    let actions = try_use_context::<WorkbenchActions>();
    let adapter = try_use_context::<SelectionAdapter>();
    let gesture_host = try_use_context::<CanvasGestureHost>();
    let rendered_scope = (app.scope)();
    use_callback(move |board_id: String| {
        let Some(scope) = rendered_scope.clone() else {
            return;
        };
        if let Some(actions) = actions {
            actions.navigate.call((scope, board_id, None));
        } else {
            navigate_board(
                &app.runtime(),
                adapter.as_ref(),
                gesture_host.as_ref(),
                app.instance_selection,
                scope,
                board_id,
            );
        }
    })
}

fn navigate_scoped(
    runtime: &Rc<Runtime>,
    adapter: Option<&SelectionAdapter>,
    gesture_host: Option<&CanvasGestureHost>,
    captured_scope: Scope,
    board_id: String,
    instance_id: Option<String>,
) {
    if runtime.scope().as_ref() != Some(&captured_scope) {
        return;
    }
    let model = runtime.model();
    let valid_board = model.accepted.as_ref().is_some_and(|snapshot| {
        snapshot
            .document
            .boards
            .iter()
            .any(|board| board.id == board_id)
            && instance_id.as_ref().is_none_or(|instance_id| {
                snapshot.document.hardware.as_ref().is_some_and(|hardware| {
                    hardware.instances.iter().any(|instance| {
                        instance.id == *instance_id && instance.board_id == board_id
                    })
                })
            })
    });
    if !valid_board {
        return;
    }
    if captured_scope.board_id == board_id && captured_scope.instance_id == instance_id {
        return;
    }
    if let Some(host) = gesture_host {
        (host.cancel_scoped)(&captured_scope);
    }
    if let Some(adapter) = adapter {
        let mut selected_context = adapter.selected_context;
        let mut anchor_scope = adapter.anchor_scope;
        selected_context.set(None);
        anchor_scope.set(None);
    }
    let _ = runtime.navigate(board_id, instance_id);
}

fn navigate_board(
    runtime: &Rc<Runtime>,
    adapter: Option<&SelectionAdapter>,
    gesture_host: Option<&CanvasGestureHost>,
    instance_selection: super::InstanceSelection,
    captured_scope: Scope,
    board_id: String,
) {
    if runtime.scope().as_ref() != Some(&captured_scope) {
        return;
    }
    let model = runtime.model();
    let Some(snapshot) = model.accepted.as_ref() else {
        return;
    };
    if !snapshot
        .document
        .boards
        .iter()
        .any(|board| board.id == board_id)
    {
        return;
    }
    let instance_id = instance_selection::resolve(
        &snapshot.document,
        snapshot.session_epoch,
        &board_id,
        instance_selection.0.peek().as_ref(),
    )
    .map(str::to_owned);
    navigate_scoped(
        runtime,
        adapter,
        gesture_host,
        captured_scope,
        board_id,
        instance_id,
    );
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum CaseInstanceEdit {
    PcbDesign(String),
    Flip(bool),
}

fn propose_case_instance_edit(
    accepted: &ProjectDoc,
    owner: &PhysicalSetupOwner,
    edit: CaseInstanceEdit,
) -> Result<ProjectDoc, String> {
    if owner.context != OwnerContext::CaseInspector {
        return Err("Case assembly controls are unavailable in this workspace".into());
    }
    let instance_id = owner
        .instance_id()
        .ok_or_else(|| "Select a physical assembly before editing its PCB setup".to_string())?;
    let mut proposed = accepted.clone();
    let hardware = proposed
        .hardware
        .as_mut()
        .ok_or_else(|| "Physical assembly setup is unavailable".to_string())?;
    let instance = hardware
        .instances
        .iter_mut()
        .find(|instance| instance.id == instance_id && instance.board_id == owner.board_id())
        .ok_or_else(|| "The selected physical assembly changed; select it again".to_string())?;
    match edit {
        CaseInstanceEdit::PcbDesign(board_id) => {
            if !proposed.boards.iter().any(|board| board.id == board_id) {
                return Err("Choose an existing PCB design".into());
            }
            instance.board_id = board_id.clone();
            if let Some(mechanical) = instance.mechanical.as_mut() {
                mechanical.board_id = board_id;
            }
        }
        CaseInstanceEdit::Flip(flipped) => instance.flipped = flipped,
    }
    Ok(proposed)
}

fn current_source(
    runtime: &Runtime,
    context: OwnerContext,
) -> Option<(AcceptedSnapshot, String, Option<String>, PhysicalSetupOwner)> {
    let accepted = crate::pcb_wiring::ready_snapshot(runtime)?;
    let model = runtime.model();
    let (board_id, instance_id) = match context {
        OwnerContext::ProjectGuide => (
            model.active_board_id.clone(),
            model.active_instance_id.clone(),
        ),
        OwnerContext::CaseInspector => {
            let scope = runtime.scope()?;
            if scope.session_epoch != accepted.session_epoch
                || scope.document_id != accepted.document.id
                || scope.board_id != model.active_board_id
            {
                return None;
            }
            (scope.board_id, scope.instance_id)
        }
    };
    if accepted.scene.revision != accepted.document.revision
        || !accepted
            .document
            .boards
            .iter()
            .any(|board| board.id == board_id)
    {
        return None;
    }
    let owner = PhysicalSetupOwner {
        context,
        owner: ScopedOwner::new(
            Scope {
                session_epoch: accepted.session_epoch,
                scope_epoch: runtime.scope_epoch(),
                document_id: accepted.document.id.clone(),
                board_id: board_id.clone(),
                instance_id: instance_id.clone(),
            },
            accepted.token,
            accepted.document.revision,
        ),
        scope_transition: None,
    };
    Some((accepted, board_id, instance_id, owner))
}

fn project_setup(
    document: Option<&ProjectDoc>,
    case_owner: Option<&PhysicalSetupOwner>,
    feedback: Option<String>,
    project_feedback: Option<String>,
    busy: bool,
) -> PhysicalSetupProjection {
    let hardware = document.and_then(|document| document.hardware.as_ref());
    let case_instance = case_owner.and_then(|owner| {
        let id = owner.instance_id()?;
        let document = document?;
        let hardware = hardware?;
        let instance = hardware
            .instances
            .iter()
            .find(|instance| instance.id == id && instance.board_id == owner.board_id())?;
        Some(CaseInstanceProjection {
            name: instance.name.clone(),
            role: instance.role.clone(),
            board_id: instance.board_id.clone(),
            board_label: if hardware
                .instances
                .iter()
                .any(|other| other.id != instance.id && other.board_id == instance.board_id)
            {
                "Shared PCB".into()
            } else {
                document
                    .boards
                    .iter()
                    .find(|board| board.id == instance.board_id)
                    .map(|board| board.name.clone())
                    .unwrap_or_else(|| instance.board_id.clone())
            },
            flipped: instance.flipped,
            has_board_reference: document
                .board_references
                .iter()
                .any(|reference| reference.board_id == instance.board_id),
        })
    });
    PhysicalSetupProjection {
        topology: hardware
            .map(|hardware| hardware.topology)
            .unwrap_or_default(),
        transport: hardware
            .map(|hardware| hardware.transport)
            .unwrap_or_default(),
        reversible: document
            .and_then(|document| document.parameters.get("reversibleLayout"))
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        case_instance,
        case_boards: document
            .map(|document| {
                document
                    .boards
                    .iter()
                    .map(|board| CaseBoardProjection {
                        id: board.id.clone(),
                        name: board.name.clone(),
                    })
                    .collect()
            })
            .unwrap_or_default(),
        feedback,
        project_feedback,
        busy,
    }
}

fn setup_intent(
    document: &ProjectDoc,
    owner: &PhysicalSetupOwner,
    intent: &PhysicalSetupIntent,
    seed: u64,
) -> Option<SetupIntent> {
    match intent {
        PhysicalSetupIntent::ProjectTopology(split) => Some(SetupIntent::Topology {
            board_id: owner.board_id().to_owned(),
            selected_instance_id: owner.instance_id().map(str::to_owned),
            split: *split,
            new_primary_id: fresh_id(document, "physical-primary", seed),
            new_secondary_id: fresh_id(document, "physical-secondary", seed),
        }),
        PhysicalSetupIntent::ProjectTransport(transport)
        | PhysicalSetupIntent::CaseTransport(transport) => Some(SetupIntent::Transport(*transport)),
        PhysicalSetupIntent::ProjectReversibleLayout(enabled) => {
            Some(SetupIntent::ReversibleLayout(*enabled))
        }
        _ => None,
    }
}

fn setup_resolver(
    owner: PhysicalSetupOwner,
    intent: PhysicalSetupIntent,
    seed: u64,
    prepared: Result<PreparedSetup, String>,
) -> EditResolver {
    EditResolver::new("physical-setup", move |accepted: &AcceptedSnapshot| {
        let prepared = match &prepared {
            Ok(prepared) => prepared,
            Err(reason) => return Resolution::Retire(reason.clone()),
        };
        if !accepted
            .document
            .boards
            .iter()
            .any(|board| board.id == owner.board_id())
        {
            return Resolution::Retire("The PCB design was deleted.".into());
        }
        let proposal = match &intent {
            PhysicalSetupIntent::CasePcbDesign(board_id) => propose_case_instance_edit(
                &accepted.document,
                &owner,
                CaseInstanceEdit::PcbDesign(board_id.clone()),
            ),
            PhysicalSetupIntent::CaseFlip(flipped) => propose_case_instance_edit(
                &accepted.document,
                &owner,
                CaseInstanceEdit::Flip(*flipped),
            ),
            intent @ (PhysicalSetupIntent::ProjectTopology(_)
            | PhysicalSetupIntent::ProjectTransport(_)
            | PhysicalSetupIntent::ProjectReversibleLayout(_)
            | PhysicalSetupIntent::CaseTransport(_)) => {
                let setup = setup_intent(&accepted.document, &owner, intent, seed)
                    .expect("every project setup intent maps to a catalogue intent");
                match boardstudio_web_catalogue::catalogue::prepare_physical_setup_proposal_with_pair(
                    &accepted.document,
                    setup,
                ) {
                    Ok(proposal) => match proposal.into_mirrored_operation(prepared.mounting_hole.as_ref()) {
                        Ok(Some((target_ids, operation))) => return Resolution::submit(target_ids, operation),
                        Ok(None) => Ok(proposal.document),
                        Err(reason) => Err(reason),
                    },
                    Err(reason) => Err(reason),
                }
            }
        };
        let proposal = match proposal {
            Ok(proposal) => proposal,
            Err(reason) => return Resolution::Retire(reason),
        };
        if proposal == *accepted.document {
            return Resolution::Unchanged;
        }
        Resolution::submit(
            vec![owner.board_id().to_owned()],
            EditOperation::ReplaceDocument {
                document: Box::new(proposal),
            },
        )
    })
}

fn navigate_after_setup(
    runtime: &Rc<Runtime>,
    accepted: &AcceptedSnapshot,
    identity: &PhysicalSetupOwner,
    intent: &PhysicalSetupIntent,
    instance_selection: super::InstanceSelection,
    activity: &OwnerActivity,
) {
    let destination = match intent {
        PhysicalSetupIntent::CasePcbDesign(board_id) => identity
            .instance_id()
            .map(|id| (board_id.clone(), id.to_owned())),
        PhysicalSetupIntent::ProjectTopology(_) => accepted
            .document
            .hardware
            .as_ref()
            .and_then(|hardware| {
                hardware
                    .instances
                    .iter()
                    .find(|instance| instance.board_id == identity.board_id())
            })
            .map(|instance| (instance.board_id.clone(), instance.id.clone())),
        _ => None,
    };
    let Some((board_id, instance_id)) = destination else {
        return;
    };
    let reassigned = expected_case_reassignment_owner(
        identity,
        &board_id,
        accepted.token,
        runtime.scope_epoch(),
    )
    .is_some_and(|owner| activity.matches(&owner, false));
    if !activity.matches(identity, false) && !reassigned {
        return;
    }
    instance_selection.reconcile(
        accepted.session_epoch,
        accepted.document.id.clone(),
        instance_id.clone(),
    );
    let _ = runtime.navigate(board_id, Some(instance_id));
}

fn fresh_id(document: &ProjectDoc, prefix: &str, operation: u64) -> String {
    let existing = document
        .hardware
        .as_ref()
        .map(|hardware| {
            hardware
                .instances
                .iter()
                .map(|instance| instance.id.as_str())
                .collect::<std::collections::BTreeSet<_>>()
        })
        .unwrap_or_default();
    let mut candidate = format!("{prefix}-{operation}");
    let mut suffix = 1_u32;
    while existing.contains(candidate.as_str()) {
        candidate = format!("{prefix}-{operation}-{suffix}");
        suffix = suffix
            .checked_add(1)
            .expect("physical setup ID suffix exhausted");
    }
    candidate
}

// The setup guide renders these controls through the page's existing entrypoint.
pub mod controller {
    use super::*;
    use boardstudio_web_ui_shared::inspector_fields::{TOUCH_CLS, ToggleField};
    use boardstudio_web_ui_shared::ui::toggle_group::{ToggleGroup, ToggleItem};

    pub fn project_setup_controls() -> Element {
        rsx! { ProjectSetupControls {} }
    }

    #[component]
    pub fn ProjectSetupControls() -> Element {
        let handle = use_context::<PhysicalSetupHandle>();
        let projection = (handle.projection)();
        let split = projection.topology == HardwareTopology::Split;
        let topology_pressed = usize::from(split);
        let transport_pressed = usize::from(projection.transport == HardwareTransport::Wired);
        let on_topology = use_callback(move |index: usize| {
            handle.submit(PhysicalSetupIntent::ProjectTopology(index == 1));
        });
        let on_transport = use_callback(move |index: usize| {
            handle.submit(PhysicalSetupIntent::ProjectTransport(if index == 0 {
                HardwareTransport::Wireless
            } else {
                HardwareTransport::Wired
            }));
        });
        let topology_options = ["One keyboard", "Split keyboard"];
        let transport_options = ["Wireless", "Wired"];
        rsx! {
            section { class: "grid gap-3.5", "aria-label": "Physical assembly",
                {setup_options_group("Keyboard configuration", topology_options, topology_pressed, projection.busy, on_topology)}
                if split {
                    {setup_options_group("Half connection", transport_options, transport_pressed, projection.busy, on_transport)}
                    p { class: "m-0 text-muted-foreground text-sm leading-normal", if projection.reversible { "Use the same PCB on both halves, turned over on the right." } else { "Both halves use front-facing assemblies." } }
                }
                ToggleField { label: "Reversible layout", checked: projection.reversible,
                    disabled_reason: projection.busy.then(|| "Physical setup is updating".to_owned()),
                    on_commit: move |checked| handle.submit(PhysicalSetupIntent::ProjectReversibleLayout(checked))
                }
                if let Some(feedback) = projection.project_feedback {
                    p { role: "status", "{feedback}" }
                }
            }
        }
    }

    fn setup_options_group(
        label: &'static str,
        options: [&'static str; 2],
        pressed: usize,
        disabled: bool,
        on_select: EventHandler<usize>,
    ) -> Element {
        rsx! {
            div { class: "grid gap-2",
                span { "{label}" }
                ToggleGroup { class: "grid! grid-cols-2 gap-2!", aria_label: label, horizontal: true, disabled,
                    pressed: Some([pressed].into_iter().collect()),
                    on_pressed_change: move |next: std::collections::HashSet<usize>| {
                        if next.contains(&0) || (next.is_empty() && pressed == 0) { on_select.call(0); }
                        else if next.contains(&1) || (next.is_empty() && pressed == 1) { on_select.call(1); }
                    },
                    for (index, option) in options.into_iter().enumerate() {
                        ToggleItem { key: "{index}", index, class: TOUCH_CLS, "{option}" }
                    }
                }
            }
        }
    }
}
