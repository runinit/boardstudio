//! Case workspace root, state hooks, guide panels, and mechanical finding navigation.
mod tree;

use crate::CaseGenerationState;
use crate::case_controller::CaseBodyInspector;
use crate::case_display::is_inspector_visible;
use crate::case_selection::{SelectedPartSummary, selected_part_summary};
use crate::mechanical_settings::{
    MechanicalSettings, MechanicalSettingsFeedback, use_mechanical_settings,
};
use crate::runtime::CadScene;
use crate::shared_viewer::{
    BodySelection, CaseBodyEditDispatch, CaseBodyEditPortal, CaseSelection, LayerSelection,
};
use boardstudio_application::{ReadModel, Scope, SelectionMode};
use boardstudio_model::model::{HardwareTopology, HardwareTransport};
use boardstudio_web_ui_model::{
    AppStore, Workspace,
    finding_navigation::{CaseTargetSelection, presented_findings},
    physical_setup::{PhysicalSetupHandle, PhysicalSetupIntent},
    selection::{SelectionAdapter, context_is_current},
    tree::{ScopedTreeContext, TreeContext},
    use_app_store,
};
use boardstudio_web_ui_shared::{
    canvas_status_footer::StatusFooter,
    findings_inspector::FindingNavigator,
    inspector_fields::{InspectorSection, SelectField, TextField, ToggleField},
    ui::{
        button::{Button, ButtonVariant},
        callout::Callout,
        input::InputType,
    },
    workbench_actions::WorkbenchActions,
    workspace_chrome::{ChromeGuideSlots, WorkspaceChrome},
};
use dioxus::prelude::*;
use std::{collections::BTreeSet, rc::Rc};
use tree::{
    DisplayAction, DisplayRequest, ObjectsInput, TreeAction, apply_display_request,
    apply_tree_action, live_admission, objects,
};

#[derive(Clone, Copy)]
pub struct CaseWorkspaceState {
    selection: CaseSelection,
    tree_expanded: Signal<BTreeSet<String>>,
    request_sequence: CopyValue<u64>,
    feedback: Signal<Rc<[MechanicalSettingsFeedback]>>,
}

fn use_case_workspace_state_signals() -> CaseWorkspaceState {
    let target = try_use_context::<CaseTargetSelection>();
    let fallback_body = use_signal(|| None::<BodySelection>);
    let fallback_layer = use_signal(|| None::<LayerSelection>);
    let (body, layer) = match target {
        Some(target) => (target.body, target.layer),
        None => (fallback_body, fallback_layer),
    };
    let selection = CaseSelection {
        body,
        layer,
        display: use_signal(std::collections::BTreeMap::new),
        body_edit_portal: CaseBodyEditPortal {
            dispatch: use_signal(|| None::<CaseBodyEditDispatch>),
            editable: use_signal(|| false),
        },
    };
    CaseWorkspaceState {
        selection,
        tree_expanded: use_signal(BTreeSet::new),
        request_sequence: use_hook(|| CopyValue::new(0_u64)),
        feedback: use_signal(|| Rc::<[MechanicalSettingsFeedback]>::from([])),
    }
}

/// Project-scoped Case workspace state (selection, tree disclosure, request ids & feedback).
/// Shares `CaseSelection.body` / `CaseSelection.layer` directly with [`CaseTargetSelection`]
/// when present in context so [`FindingNavigator`] and Case stay in sync with zero effects.
pub fn use_case_workspace_state() -> CaseWorkspaceState {
    let state = use_case_workspace_state_signals();
    use_context_provider(|| state);
    use_context_provider(|| state.selection);
    use_context_provider(|| state.target_selection());
    state
}

impl CaseWorkspaceState {
    pub fn selection(self) -> CaseSelection {
        self.selection
    }

    pub fn tree_expanded(self) -> Signal<BTreeSet<String>> {
        self.tree_expanded
    }

    pub fn target_selection(self) -> CaseTargetSelection {
        CaseTargetSelection {
            body: self.selection.body,
            layer: self.selection.layer,
        }
    }

    pub(crate) fn request_sequence(self) -> CopyValue<u64> {
        self.request_sequence
    }

    pub(crate) fn feedback(self) -> Signal<Rc<[MechanicalSettingsFeedback]>> {
        self.feedback
    }
}

/// Inline Case basics section rendered inside the Setup Guide's Case step.
#[component]
pub fn CaseGuideBasicsPanel() -> Element {
    rsx! { MechanicalSettings { basics_only: true } }
}

/// Full Case mechanical settings view when Setup Guide opens full case settings.
#[component]
pub fn CaseGuideFullSettingsPanel(
    #[props(default)] on_back: Option<EventHandler<()>>,
    #[props(default)] on_show_finding: Option<EventHandler<String>>,
) -> Element {
    if let Some(on_back) = on_back {
        rsx! {
            aside {
                class: "flex min-h-0 flex-1 flex-col bg-card p-4 [&>header]:flex [&>header]:items-center [&>header]:gap-3 [&>header]:pb-4 [&>header_h2]:m-0 [&>header_h2]:text-lg",
                "aria-label": "Full case settings",
                header {
                    Button {
                        variant: ButtonVariant::Secondary,
                        class: "max-[960px]:h-control-touch [@media(pointer:coarse)]:h-control-touch",
                        aria_label: "Back to setup guide",
                        onclick: move |_| on_back.call(()),
                        svg {
                            width: "20",
                            height: "20",
                            view_box: "0 0 24 24",
                            fill: "none",
                            stroke: "currentColor",
                            stroke_width: "1.8",
                            "aria-hidden": "true",
                            path { d: "M19 12H5m7-7-7 7 7 7" }
                        }
                        "Back to guide"
                    }
                    h2 { "Case settings" }
                }
                div { class: "min-h-0 overflow-y-auto",
                    MechanicalSettings { on_show_finding }
                }
            }
        }
    } else {
        rsx! { MechanicalSettings { on_show_finding } }
    }
}

#[component]
pub fn CaseWorkspace(
    #[props(default)] guide: ChromeGuideSlots,
    #[props(default)] on_show_configured_board: Option<EventHandler<String>>,
) -> Element {
    let store = use_app_store();
    let scope_slice = (store.scope)();
    let snapshot = store.accepted_snapshot();
    let _selection = store.selection.read();
    let _cad_scene = store.previews.cad_scene.read();
    let _instance_selection = store.instance_selection.0.read();
    let _workspace = (store.workspace)();
    let _objects_open = (store.panels.objects_open)();
    let _inspector_open = (store.panels.inspector_open)();
    let _lifecycle = (store.lifecycle)();

    let adapter = use_context::<SelectionAdapter>();
    let actions = use_context::<WorkbenchActions>();
    let physical_setup = try_use_context::<PhysicalSetupHandle>();
    let _case_generation = use_context::<CaseGenerationState>();
    let _navigator = try_use_context::<FindingNavigator>();

    let existing_case_state = try_use_context::<CaseWorkspaceState>();
    let fallback_case_state = use_case_workspace_state_signals();
    let case_state = existing_case_state.unwrap_or(fallback_case_state);
    use_context_provider(|| case_state);
    use_context_provider(|| case_state.selection());

    let runtime = store.runtime();
    let model = Rc::new(runtime.model());
    let scope = scope_slice.or_else(|| runtime.scope());
    let instance_scope_pending = !store.instance_selection.is_current(&model);

    let on_show_mechanical_finding =
        on_show_mechanical_finding_handler(store, scope.clone(), &model, case_state.selection());
    let mechanical_settings = use_mechanical_settings(case_state, on_show_mechanical_finding);
    let settings_slot = use_context_provider(|| {
        crate::mechanical_settings::MechanicalSettingsSlot(Rc::new(std::cell::RefCell::new(
            mechanical_settings.clone(),
        )))
    });
    *settings_slot.0.borrow_mut() = mechanical_settings.clone();

    let selection = case_state.selection();
    let scene = scope
        .as_ref()
        .and_then(|s| workspace_display_scene(runtime.cad_scene(), s));
    let body = scope.as_ref().and_then(|view_scope| {
        selection
            .body
            .read()
            .as_ref()
            .filter(|selection| selection.scope == *view_scope)
            .map(|selection| selection.body_id.clone())
    });
    let layer = scope
        .as_ref()
        .map(|view_scope| selection.layer_id(view_scope))
        .unwrap_or_default();
    let context = scope.as_ref().and_then(|view_scope| {
        adapter
            .selected_context
            .read()
            .clone()
            .filter(|selected| selected.scope == *view_scope)
    });
    let selected_part = context
        .as_ref()
        .filter(|selected| context_is_current(&model, &selected.scope, &selected.context))
        .and_then(|selected| selected_part_summary(&model, Some(selected)));

    let fallback_show_configured_board = {
        let navigate = actions.navigate;
        let current_scope = scope.clone();
        use_callback(move |board_id: String| {
            if let Some(scope) = current_scope.clone() {
                navigate.call((scope, board_id, None));
            }
        })
    };
    let show_configured_board = on_show_configured_board.unwrap_or(fallback_show_configured_board);

    let workspace_sig = store.workspace;
    let navigate = actions.navigate;
    // Stable across renders; the admission owner is rebuilt from live state per
    // call so actions validate against the current snapshot.
    let action_runtime = runtime.clone();
    let action_adapter = adapter.clone();
    let on_action = use_callback(move |action: TreeAction| {
        if workspace_sig() != Workspace::Case {
            return;
        }
        let Some(admission) = live_admission(store, &action_runtime, &action_adapter, case_state)
        else {
            return;
        };
        apply_tree_action(action, &admission, navigate);
    });
    let display_runtime = runtime.clone();
    let display_adapter = adapter.clone();
    let on_display = use_callback(move |request: DisplayRequest| {
        if workspace_sig() != Workspace::Case {
            return;
        }
        let Some(admission) = live_admission(store, &display_runtime, &display_adapter, case_state)
        else {
            return;
        };
        apply_display_request(request, &admission);
    });

    let objects_view = objects(ObjectsInput {
        model: model.as_ref(),
        scope: scope.clone(),
        instance_scope_pending,
        scene: scene.clone(),
        selected_context: adapter.selected_context,
        selected_body_id: body,
        selected_layer_id: layer.clone(),
        case_selection: selection,
        expanded: case_state.tree_expanded(),
        on_action,
        on_select: actions.select_tree,
        on_display,
    });
    let inspector_view = inspector(InspectorInput {
        physical_setup,
        generated: mechanical_settings.is_generated(),
        instance_scope_pending,
        scope,
        scene,
        case_selection: selection,
        selected_layer_id: layer,
        selected_context: context,
        selected_part_summary: selected_part,
        on_show_configured_board: show_configured_board,
        on_display,
    });
    let canvas_view = canvas(instance_scope_pending);
    let findings_count = snapshot.as_ref().map_or(0, |snap| {
        presented_findings(&snap.scene.findings, &snap.document).len()
    });
    let status = StatusFooter {
        count: findings_count,
        part_position: None,
    }
    .summary(store.camera.read().zoom);

    rsx! {
        WorkspaceChrome {
            workspace: Workspace::Case,
            objects: objects_view,
            inspector: inspector_view,
            toolbar: rsx! {},
            canvas: canvas_view,
            status,
            guide,
        }
    }
}

struct InspectorInput {
    physical_setup: Option<PhysicalSetupHandle>,
    generated: bool,
    instance_scope_pending: bool,
    scope: Option<Scope>,
    scene: Option<Rc<CadScene>>,
    case_selection: CaseSelection,
    selected_layer_id: String,
    selected_context: Option<ScopedTreeContext>,
    selected_part_summary: Option<SelectedPartSummary>,
    on_show_configured_board: EventHandler<String>,
    on_display: EventHandler<DisplayRequest>,
}

fn workspace_display_scene(scene: Option<Rc<CadScene>>, scope: &Scope) -> Option<Rc<CadScene>> {
    scene.filter(|s| {
        crate::case_generation_lifecycle::same_owner_completed_scene_for_display(
            s.exact, &s.scope, scope,
        )
    })
}

fn canvas(instance_scope_pending: bool) -> Element {
    if instance_scope_pending {
        rsx! { p { role: "status", "Selecting physical assembly…" } }
    } else {
        rsx! { crate::cad_presentation::CasePanel {} }
    }
}

fn inspector(input: InspectorInput) -> Element {
    let generated = input.generated;
    let pcb_sel = input.selected_context.as_ref().is_some_and(|s| {
        matches!(
            &s.context,
            TreeContext::Key { .. } | TreeContext::Component { .. }
        )
    });
    let active_display_layer = input.scope.as_ref().and_then(|scope| {
        let id = input.selected_layer_id.as_str();
        let valid = id == "pcb"
            || input.scene.as_ref().is_some_and(|s| {
                s.exact
                    && s.scope == *scope
                    && (s.mechanical.as_ref().is_some_and(|a| {
                        a.stack.iter().any(|l| l.id == id)
                            || (id == "gaskets" && !a.gasket_supports.is_empty())
                    }) || (id.starts_with("gasket:")
                        && s.result.bodies.iter().any(|b| b.id == id)))
            });
        (generated && !id.is_empty() && valid).then(|| (scope.clone(), id.to_owned()))
    });
    let show_generated_note = active_display_layer.is_none() && !pcb_sel;
    let display = input
        .scope
        .as_ref()
        .map(|s| input.case_selection.display_value(s))
        .unwrap_or_default();
    let visible = active_display_layer
        .as_ref()
        .is_some_and(|(_, id)| is_inspector_visible(&display, id));
    let color = active_display_layer
        .as_ref()
        .and_then(|(_, id)| display.color(id))
        .unwrap_or("#b4bac2")
        .to_owned();
    let (on_disp, adl_c, adl_r, adl_v) = (
        input.on_display,
        active_display_layer.clone(),
        active_display_layer.clone(),
        active_display_layer.clone(),
    );
    let physical_handle = input.physical_setup;
    let physical_proj = physical_handle
        .map(|handle| (handle.projection)())
        .unwrap_or_default();
    rsx! {
        section { "aria-label": "Case Inspector",
            if input.instance_scope_pending { p { role: "status", "Selecting physical assembly…" } }
            if let Some(summary) = input.selected_part_summary.as_ref() {
                p { class: "m-0 px-3.5 pt-2.5 text-sm text-muted-foreground", "aria-label": "Current selection", "{summary.breadcrumb}" }
            }
            if !input.instance_scope_pending {
                section { class: "grid gap-2 border-b border-border py-2.5", "aria-label": "Physical assembly",
                    if let Some(inst) = physical_proj.case_instance.clone() {
                        InspectorSection { title: "Assembly setup", default_open: false,
                            if physical_proj.topology == HardwareTopology::Split {
                                SelectField::<String> {
                                    label: "Half connection".to_owned(),
                                    value: (if physical_proj.transport == HardwareTransport::Wired { "wired" } else { "wireless" }).to_owned(),
                                    options: vec![("wireless".into(), "Wireless · local battery on each half".into()), ("wired".into(), "Wired serial · local power on each half".into())],
                                    disabled: physical_proj.busy,
                                    on_commit: move |v: String| {
                                        if let Some(handle) = physical_handle {
                                            handle.submit(PhysicalSetupIntent::CaseTransport(if v == "wired" { HardwareTransport::Wired } else { HardwareTransport::Wireless }));
                                        }
                                    },
                                }
                                if physical_proj.transport == HardwareTransport::Wired {
                                    Callout { "Use a straight TRRS cable: tip and ring 2 carry crossed TX/RX, sleeve is ground, ring 1 is unused." }
                                }
                            }
                            p { "{inst.name} · {inst.board_label} · {inst.role}" }
                            SelectField::<String> {
                                label: "PCB design".to_owned(), value: inst.board_id.clone(),
                                options: physical_proj.case_boards.iter().map(|b| (b.id.clone(), b.name.clone())).collect(),
                                disabled: physical_proj.busy,
                                on_commit: move |id: String| {
                                    if let Some(handle) = physical_handle {
                                        handle.submit(PhysicalSetupIntent::CasePcbDesign(id));
                                    }
                                },
                            }
                            ToggleField {
                                label: "Turn PCB over for this half".to_owned(), checked: inst.flipped,
                                disabled_reason: physical_proj.busy.then(|| "Updating…".into()),
                                on_commit: move |v: bool| {
                                    if let Some(handle) = physical_handle {
                                        handle.submit(PhysicalSetupIntent::CaseFlip(v));
                                    }
                                },
                            }
                            if inst.has_board_reference { Callout { "Imported routing is a reference. Review it after changing the assembly." } }
                        }
                    }
                    if let Some(fb) = physical_proj.feedback.clone() { p { role: "status", "{fb}" } }
                }
                MechanicalSettings {}
                if generated && active_display_layer.is_some() {
                    section { "aria-label": "Part appearance",
                        h3 { "Display" }
                        TextField { id: format!("case-part-colour-{}", dioxus::core::current_scope_id().0), label: "Colour".to_owned(), r#type: InputType::Color, aria_label: "Part colour", value: color,
                            oninput: move |e: FormEvent| if let Some((s, id)) = &adl_c { on_disp.call(DisplayRequest { target_scope: s.clone(), id: id.clone(), action: DisplayAction::SetColor(e.value()) }); } }
                        Button { variant: ButtonVariant::Secondary, button_type: "button",
                            onclick: move |_| if let Some((s, id)) = &adl_r { on_disp.call(DisplayRequest { target_scope: s.clone(), id: id.clone(), action: DisplayAction::ResetColor }); }, "Reset colour" }
                        ToggleField { label: "Visible".to_owned(), checked: visible,
                            on_commit: move |_| if let Some((s, id)) = &adl_v { on_disp.call(DisplayRequest { target_scope: s.clone(), id: id.clone(), action: DisplayAction::ToggleVisibility }); } }
                    }
                }
            }
            div { hidden: input.instance_scope_pending || (generated && !show_generated_note),
                CaseBodyInspector { on_show_configured_board: input.on_show_configured_board }
            }
        }
    }
}

pub fn on_show_configured_board_handler(
    mut navigate: impl FnMut((Scope, String, Option<String>)) + 'static,
    scope: Scope,
) -> EventHandler<String> {
    // `use_callback` swaps its inner closure every render, so the captured
    // `navigate`/`scope` are always current — no staging borrow is held
    // across the navigation call.
    use_callback(move |board_id: String| {
        navigate((scope.clone(), board_id, None));
    })
}

pub fn on_show_mechanical_finding_handler(
    store: AppStore,
    current_scope: Option<Scope>,
    model: &ReadModel,
    case_selection: CaseSelection,
) -> EventHandler<String> {
    let captured_scope = current_scope;
    let captured_token = model.accepted.as_ref().map(|snapshot| snapshot.token);
    let captured_revision = model
        .accepted
        .as_ref()
        .map(|snapshot| snapshot.document.revision);
    let runtime = store.runtime();
    let mut workspace = store.workspace;
    let mut inspect_open = store.panels.inspector_open;
    let instance_selection = store.instance_selection;
    let mut case_selection = case_selection;
    use_callback(move |finding_id: String| {
        let Some(scope) = captured_scope.as_ref() else {
            return;
        };
        let model = runtime.model();
        if runtime.scope().as_ref() != Some(scope)
            || !instance_selection.is_current(&model)
            || model.accepted.as_ref().is_none_or(|current| {
                Some(current.token) != captured_token
                    || Some(current.document.revision) != captured_revision
            })
        {
            return;
        }
        let Some(snapshot) = model.accepted.as_ref() else {
            return;
        };
        let (token, revision) = (snapshot.token, snapshot.document.revision);
        let resolved_assembly = runtime
            .resolve_mechanical_settings(
                snapshot.clone(),
                scope.clone(),
                snapshot.document.as_ref().clone(),
            )
            .ok()
            .map(|(assembly, _)| assembly);
        let scene = runtime
            .cad_scene()
            .filter(|scene| &scene.scope == scope && Some(scene.token) == captured_token);
        let assembly = resolved_assembly
            .as_ref()
            .or_else(|| scene.as_ref().and_then(|scene| scene.mechanical.as_ref()));
        let Some(assembly) = assembly else {
            return;
        };
        let captured_document = &snapshot.document;
        let Some(finding) = assembly
            .diagnostics
            .iter()
            .find(|finding| finding.id == finding_id)
        else {
            return;
        };
        if let Some(layer) = assembly.stack.iter().find(|layer| {
            finding.target_ids.contains(&layer.id)
                || assembly.case.bodies.iter().any(|entry| {
                    entry.body.id == layer.id
                        && entry.body.mounts.as_ref().is_some_and(|mounts| {
                            mounts
                                .iter()
                                .any(|mount| finding.target_ids.contains(&mount.id))
                        })
                })
        }) {
            case_selection.focus_layer(scope.clone(), token, revision, layer.id.clone());
            workspace.set(Workspace::Case);
        } else if let Some(body) = captured_document
            .case_bodies
            .iter()
            .find(|body| body.board_id == scope.board_id && finding.target_ids.contains(&body.id))
        {
            case_selection.focus_layer(scope.clone(), token, revision, body.id.clone());
            case_selection.body.set(Some(BodySelection {
                scope: scope.clone(),
                body_id: body.id.clone(),
            }));
            workspace.set(Workspace::Case);
        } else {
            let Some(board) = captured_document
                .boards
                .iter()
                .find(|board| board.id == scope.board_id)
            else {
                return;
            };
            let part_ids = finding
                .target_ids
                .iter()
                .filter(|id| board.part_ids.contains(id))
                .cloned()
                .collect::<Vec<_>>();
            if !part_ids.is_empty() {
                let _ = runtime.select_parts(part_ids, Vec::new(), SelectionMode::Replace);
                workspace.set(Workspace::Layout);
            }
        }
        inspect_open.set(true);
        runtime.report(finding.message.clone());
    })
}
