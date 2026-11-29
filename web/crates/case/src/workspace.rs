//! Case workspace root, state hooks, guide panels, and mechanical finding navigation.
mod tree;

use crate::case_controller::CaseBodyInspector;
use crate::case_display::is_inspector_visible;
use crate::case_selection::selected_part_summary;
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
    tree::TreeContext,
    use_app_store,
};
use boardstudio_web_ui_shared::{
    canvas_status_footer::StatusFooter,
    inspector_fields::{SelectField, TextField, ToggleField},
    panels::{PanelSide, WorkspacePanelTabs, select_panel},
    ui::{
        button::{Button, ButtonVariant},
        callout::Callout,
        input::InputType,
    },
    workbench_actions::{WorkbenchActions, jump_to_inspector_selector},
    workspace_chrome::{ChromeGuideSlots, WorkspaceChrome},
};
use dioxus::prelude::*;
use std::{collections::BTreeSet, rc::Rc};
use tree::{
    DisplayAction, DisplayRequest, ObjectsInput, TreeAction, apply_display_request,
    apply_tree_action, objects,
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
    #[props(default)] on_show_finding: Option<EventHandler<String>>,
) -> Element {
    rsx! { MechanicalSettings { on_show_finding } }
}

#[component]
pub fn CaseWorkspace(#[props(default)] guide: ChromeGuideSlots) -> Element {
    let store = use_app_store();
    let scope_slice = (store.scope)();
    let snapshot = store.accepted_snapshot();
    let _selection = store.selection.read();
    let _cad_scene = store.previews.cad_scene.read();
    let _instance_selection = store.instance_selection.0.read();
    let _workspace = (store.workspace)();
    let _panel_active = (store.panels.active)();
    let _lifecycle = (store.lifecycle)();

    let adapter = use_context::<SelectionAdapter>();
    let actions = use_context::<WorkbenchActions>();
    let physical_setup = try_use_context::<PhysicalSetupHandle>();

    let existing_case_state = try_use_context::<CaseWorkspaceState>();
    let fallback_case_state = use_case_workspace_state_signals();
    let case_state = existing_case_state.unwrap_or(fallback_case_state);
    use_context_provider(|| case_state);
    use_context_provider(|| case_state.selection());

    let runtime = store.runtime();
    let model = Rc::new(runtime.model());
    let scope = scope_slice.or_else(|| runtime.scope());
    let mut case_transient =
        use_signal(boardstudio_web_ui_shared::viewport_3d::TransientView::default);
    use_effect(use_reactive((&scope,), move |_| {
        case_transient.set(boardstudio_web_ui_shared::viewport_3d::TransientView::default());
    }));
    use_context_provider(|| crate::cad_presentation::CaseTransientView(case_transient));
    let viewport_bridge = boardstudio_web_ui_shared::viewport_3d::use_viewport_3d_bridge();
    use_context_provider(|| viewport_bridge);
    let instance_scope_pending = !store.instance_selection.is_current(&model);

    let on_show_mechanical_finding =
        on_show_mechanical_finding_handler(store, scope.clone(), &model, case_state.selection());
    let mechanical_settings = use_mechanical_settings(case_state, on_show_mechanical_finding);
    let settings_slot =
        boardstudio_web_ui_model::state::use_reactive_slot(mechanical_settings.clone());
    use_context_provider(|| crate::mechanical_settings::MechanicalSettingsSlot(settings_slot));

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

    let show_configured_board = {
        let navigate = actions.navigate;
        let current_scope = scope.clone();
        use_callback(move |board_id: String| {
            if let Some(scope) = current_scope.clone() {
                navigate.call((scope, board_id, None));
            }
        })
    };

    let navigate = actions.navigate;
    let action_runtime = runtime.clone();
    let action_adapter = adapter.clone();
    let on_action = use_callback(move |action: TreeAction| {
        apply_tree_action(
            action,
            store,
            &action_runtime,
            &action_adapter,
            case_state,
            navigate,
        );
    });
    let display_runtime = runtime.clone();
    let on_display = use_callback(move |request: DisplayRequest| {
        apply_display_request(request, store, &display_runtime, case_state);
    });

    let on_open_settings = use_callback(move |()| {
        jump_to_inspector_selector(
            store,
            store.workspace,
            PanelSide::Inspector,
            "[aria-label='Build readiness'] [data-slot='button'], [aria-label='Build readiness']",
            false,
        );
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
        on_open_settings,
        generation_ready: mechanical_settings.generation_ready,
    });
    let generated = mechanical_settings.is_generated();
    let pcb_sel = context.as_ref().is_some_and(|s| {
        matches!(
            &s.context,
            TreeContext::Key { .. } | TreeContext::Component { .. }
        )
    });
    let active_display_layer = scope.as_ref().and_then(|scope| {
        let id = layer.as_str();
        let valid = id == "pcb"
            || scene.as_ref().is_some_and(|s| {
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
    let display = scope
        .as_ref()
        .map(|s| selection.display_value(s))
        .unwrap_or_default();
    let visible = active_display_layer
        .as_ref()
        .is_some_and(|(_, id)| is_inspector_visible(&display, id));
    let color = active_display_layer
        .as_ref()
        .and_then(|(_, id)| display.color(id))
        .unwrap_or("#b4bac2")
        .to_owned();
    let (adl_c, adl_r, adl_v) = (
        active_display_layer.clone(),
        active_display_layer.clone(),
        active_display_layer.clone(),
    );
    let physical_proj = physical_setup
        .map(|handle| (handle.projection)())
        .unwrap_or_default();
    let inspector_view = rsx! {
        div { class: "od-panel-stack",
            if instance_scope_pending { p { class: "od-hint", role: "status", "Selecting physical assembly…" } }
            if let Some(summary) = selected_part.as_ref() {
                p { class: "od-hint", "aria-label": "Current selection", "{summary.breadcrumb}" }
            }
            if !instance_scope_pending {
                crate::cad_presentation::CaseBuildReadinessCard {
                    generation_ready: mechanical_settings.generation_ready,
                }
                if physical_proj.case_instance.is_some() || physical_proj.feedback.is_some() {
                    section { class: "od-panel-section", "aria-label": "Physical assembly",
                        if let Some(inst) = physical_proj.case_instance.clone() {
                            boardstudio_web_ui_shared::inspector_primitives::DisclosureCard {
                                title: "Assembly setup".to_owned(),
                                default_open: false,
                                if physical_proj.topology == HardwareTopology::Split {
                                    SelectField::<String> {
                                        label: "Half connection".to_owned(),
                                        value: (if physical_proj.transport == HardwareTransport::Wired { "wired" } else { "wireless" }).to_owned(),
                                        options: vec![("wireless".into(), "Wireless · local battery on each half".into()), ("wired".into(), "Wired serial · local power on each half".into())],
                                        disabled: physical_proj.busy,
                                        on_commit: move |v: String| {
                                            if let Some(handle) = physical_setup {
                                                handle.submit(PhysicalSetupIntent::CaseTransport(if v == "wired" { HardwareTransport::Wired } else { HardwareTransport::Wireless }));
                                            }
                                        },
                                    }
                                    if physical_proj.transport == HardwareTransport::Wired {
                                        Callout { "Use a straight TRRS cable: tip and ring 2 carry crossed TX/RX, sleeve is ground, ring 1 is unused." }
                                    }
                                }
                                p { class: "od-hint", "{inst.name} · {inst.board_label} · {inst.role}" }
                                SelectField::<String> {
                                    label: "PCB design".to_owned(), value: inst.board_id.clone(),
                                    options: physical_proj.case_boards.iter().map(|b| (b.id.clone(), b.name.clone())).collect(),
                                    disabled: physical_proj.busy,
                                    on_commit: move |id: String| {
                                        if let Some(handle) = physical_setup {
                                            handle.submit(PhysicalSetupIntent::CasePcbDesign(id));
                                        }
                                    },
                                }
                                ToggleField {
                                    label: "Turn PCB over for this half".to_owned(), checked: inst.flipped,
                                    disabled_reason: physical_proj.busy.then(|| "Updating…".into()),
                                    on_commit: move |v: bool| {
                                        if let Some(handle) = physical_setup {
                                            handle.submit(PhysicalSetupIntent::CaseFlip(v));
                                        }
                                    },
                                }
                                if inst.has_board_reference { Callout { "Imported routing is a reference. Review it after changing the assembly." } }
                            }
                        }
                        if let Some(fb) = physical_proj.feedback.clone() { p { class: "od-hint", role: "status", "{fb}" } }
                    }
                }
                MechanicalSettings {}
                if generated && active_display_layer.is_some() {
                    section { class: "od-panel-section", "aria-label": "Part appearance",
                        boardstudio_web_ui_shared::inspector_primitives::SectionHeading {
                            title: "Part appearance".to_owned(),
                        }
                        TextField { id: format!("case-part-colour-{}", dioxus::core::current_scope_id().0), label: "Colour".to_owned(), r#type: InputType::Color, aria_label: "Part colour", value: color,
                            oninput: move |e: FormEvent| if let Some((s, id)) = &adl_c { on_display.call(DisplayRequest { target_scope: s.clone(), id: id.clone(), action: DisplayAction::SetColor(e.value()) }); } }
                        Button { variant: ButtonVariant::Secondary, button_type: "button", class: "justify-self-start",
                            onclick: move |_| if let Some((s, id)) = &adl_r { on_display.call(DisplayRequest { target_scope: s.clone(), id: id.clone(), action: DisplayAction::ResetColor }); }, "Reset colour" }
                        ToggleField { label: "Visible".to_owned(), checked: visible,
                            on_commit: move |_| if let Some((s, id)) = &adl_v { on_display.call(DisplayRequest { target_scope: s.clone(), id: id.clone(), action: DisplayAction::ToggleVisibility }); } }
                    }
                }
            }
            div { hidden: instance_scope_pending || (generated && !show_generated_note),
                CaseBodyInspector { on_show_configured_board: show_configured_board }
            }
        }
    };
    let canvas_view = if instance_scope_pending {
        rsx! { p { role: "status", "Selecting physical assembly…" } }
    } else {
        rsx! { crate::cad_presentation::CasePanel { show_inline_controls: guide.active } }
    };
    // Generation/export controls share `CasePanel`'s action state (no duplicate
    // generation effects) and stay hidden while the assembly is still resolving.
    let (toolbar_view, toolbar_shelf, toolbar_shelf_open) =
        crate::cad_presentation::use_case_toolbar_parts(
            !instance_scope_pending && !guide.active,
            mechanical_settings.generation_ready,
        );
    let has_generated_bodies = scene
        .as_ref()
        .is_some_and(|s| s.result.bodies.iter().any(|body| body.id != "pcb"));
    use_effect(use_reactive(
        (&has_generated_bodies,),
        move |(has_generated_bodies,)| {
            if !has_generated_bodies
                && case_transient.peek().assembly
                    != boardstudio_web_ui_shared::viewport_3d::AssemblyView::Assembled
            {
                case_transient.with_mut(|view| {
                    view.assembly = boardstudio_web_ui_shared::viewport_3d::AssemblyView::Assembled;
                });
            }
        },
    ));
    let presented = snapshot
        .as_ref()
        .map(|snap| presented_findings(&snap.scene.findings, &snap.document))
        .unwrap_or_default();
    // Case is strictly 3D-only: the dock never renders a 2D | 3D switch.
    let status = StatusFooter::from_findings(&presented).summary(100.0, None, None);

    rsx! {
        WorkspaceChrome {
            workspace: Workspace::Case,
            panel_tabs: WorkspacePanelTabs::for_workspace(Workspace::Case),
            objects: objects_view,
            inspector: inspector_view,
            toolbar: Some(toolbar_view),
            toolbar_shelf,
            toolbar_shelf_open,
            canvas: canvas_view,
            status,
            guide,
        }
    }
}

fn workspace_display_scene(scene: Option<Rc<CadScene>>, scope: &Scope) -> Option<Rc<CadScene>> {
    scene.filter(|s| {
        crate::case_generation_lifecycle::same_owner_completed_scene_for_display(
            s.exact, &s.scope, scope,
        )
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
    let panels = store.panels;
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
        let resolution = runtime
            .resolve_accepted_mechanical_settings(snapshot.clone(), scope.clone())
            .ok();
        let scene = runtime
            .cad_scene()
            .filter(|scene| &scene.scope == scope && Some(scene.token) == captured_token);
        let assembly = resolution
            .as_ref()
            .map(|(assembly, _)| assembly.as_ref())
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
        let target = |id: &str| finding.target_ids.iter().any(|target| target == id);
        let code = finding
            .id
            .strip_prefix("mechanical:")
            .unwrap_or(&finding.id);
        let configuration = resolution.as_ref().map(|(_, config)| config);
        let selector = if code.starts_with("pair:") {
            Some("[data-case-finding='pair']")
        } else if target("battery") || code.starts_with("battery-") {
            Some("[data-case-finding='battery']")
        } else if configuration.is_some_and(|config| {
            config.openings.iter().flatten().any(|opening| {
                target(&opening.id) || opening.vertices.iter().any(|vertex| target(&vertex.id))
            })
        }) || code.starts_with("opening-")
        {
            Some("[data-case-finding='opening']")
        } else if matches!(
            code.split(':').next(),
            Some(
                "switch-family"
                    | "profile"
                    | "profile-empty"
                    | "engagement"
                    | "thickness"
                    | "qualification"
            )
        ) || configuration.is_some_and(|config| {
            config
                .profiles
                .iter()
                .any(|profile| target(&profile.definition_id))
        }) {
            Some("[data-case-finding='profile']")
        } else {
            None
        };
        if let Some(support) = assembly.gasket_supports.iter().find(|support| {
            target(&support.id)
                || finding.target_ids.iter().any(|id| {
                    crate::mechanical_settings::gasket_support_id(id) == Some(support.id.as_str())
                })
        }) {
            case_selection.focus_layer(
                scope.clone(),
                token,
                revision,
                format!("gasket:{}:lower", support.id),
            );
            workspace.set(Workspace::Case);
        } else if let Some(selector) = selector {
            case_selection.clear_layer_for_scope(scope);
            workspace.set(Workspace::Case);
            jump_to_inspector_selector(store, workspace, PanelSide::Inspector, selector, false);
        } else if let Some(layer) = assembly.stack.iter().find(|layer| {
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
        select_panel(panels, Some(PanelSide::Inspector));
        runtime.report(finding.message.clone());
    })
}
