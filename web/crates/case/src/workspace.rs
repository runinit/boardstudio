//! Case workspace root, state hooks, guide panels, and mechanical finding navigation.
mod tree;

use crate::case_display::is_inspector_visible;
use crate::case_selection::selected_part_summary;
use crate::mechanical_settings::{
    MechanicalSettings, MechanicalSettingsFeedback, use_mechanical_settings,
};
use crate::runtime::CadScene;
use crate::shared_viewer::{CaseSelection, LayerSelection};
use boardstudio_application::{ReadModel, Scope, SelectionMode};
use boardstudio_model::model::{HardwareTopology, HardwareTransport};
use boardstudio_web_ui_model::{
    AppStore, Workspace,
    finding_navigation::{CaseTargetSelection, presented_findings},
    physical_setup::{
        CaseInstanceProjection, PhysicalSetupHandle, PhysicalSetupIntent, PhysicalSetupProjection,
    },
    selection::SelectionAdapter,
    use_app_store,
};
use boardstudio_web_ui_shared::{
    canvas_status_footer::{CanvasBottomDock, StatusFooter},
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

#[component]
fn AssemblySetupBody(
    physical_proj: PhysicalSetupProjection,
    inst: CaseInstanceProjection,
) -> Element {
    let physical_setup = try_use_context::<PhysicalSetupHandle>();
    rsx! {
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

pub use tree::CaseWorkspaceState;

fn use_case_workspace_state_signals() -> CaseWorkspaceState {
    let target = try_use_context::<CaseTargetSelection>();
    let fallback_layer = use_signal(|| None::<LayerSelection>);
    let layer = match target {
        Some(target) => target.layer,
        None => fallback_layer,
    };
    let selection = CaseSelection {
        layer,
        display: use_signal(std::collections::BTreeMap::new),
    };
    CaseWorkspaceState {
        selection,
        tree_expanded: use_signal(BTreeSet::new),
        edit_mode: use_signal(|| None::<usize>),
        request_sequence: use_hook(|| CopyValue::new(0_u64)),
        feedback: use_signal(|| Rc::<[MechanicalSettingsFeedback]>::from([])),
    }
}

/// Project-scoped Case workspace state (selection, tree disclosure, request ids & feedback).
/// Shares `CaseSelection.layer` directly with [`CaseTargetSelection`]
/// when present in context so [`FindingNavigator`] and Case stay in sync with zero effects.
pub fn use_case_workspace_state() -> CaseWorkspaceState {
    let state = use_case_workspace_state_signals();
    let placement_draft = crate::case_viewport::use_placement_draft_controller();
    use_context_provider(|| state);
    use_context_provider(|| state.selection);
    use_context_provider(|| state.target_selection());
    use_context_provider(|| placement_draft);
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
            layer: self.selection.layer,
        }
    }

    pub(crate) fn request_sequence(self) -> CopyValue<u64> {
        self.request_sequence
    }

    pub(crate) fn feedback(self) -> Signal<Rc<[MechanicalSettingsFeedback]>> {
        self.feedback
    }

    pub(crate) fn edit_mode(self) -> Signal<Option<usize>> {
        self.edit_mode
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

#[derive(Clone, Copy)]
pub(crate) struct CaseDiagnosticsTrigger(pub Signal<bool>);

#[component]
pub fn CaseWorkspace(#[props(default)] guide: ChromeGuideSlots) -> Element {
    let _span = boardstudio_web_runtime::perf::PerfSpan::new("bs:case_workspace_render");
    #[cfg(test)]
    WORKSPACE_RENDERS.with(|count| count.set(count.get() + 1));
    let store = use_app_store();
    let scope_slice = (store.scope)();
    let snapshot = store.accepted_snapshot();

    let adapter = use_context::<SelectionAdapter>();
    let actions = use_context::<WorkbenchActions>();
    let physical_setup = try_use_context::<PhysicalSetupHandle>();

    let existing_case_state = try_use_context::<CaseWorkspaceState>();
    let fallback_case_state = use_case_workspace_state_signals();
    let case_state = existing_case_state.unwrap_or(fallback_case_state);
    use_context_provider(|| case_state);
    use_context_provider(|| case_state.selection());

    let runtime = store.runtime();
    let scope = scope_slice.or_else(|| runtime.scope());
    let mut case_transient =
        use_signal(boardstudio_web_ui_shared::viewport_3d::TransientView::default);
    let mut diagnostics_open = use_signal(|| false);
    use_context_provider(|| CaseDiagnosticsTrigger(diagnostics_open));
    let mut edit_mode = case_state.edit_mode();
    use_effect(use_reactive((&scope,), move |_| {
        let default = boardstudio_web_ui_shared::viewport_3d::TransientView::default();
        if *case_transient.peek() != default {
            case_transient.set(default);
        }
        if *diagnostics_open.peek() {
            diagnostics_open.set(false);
        }
        if edit_mode.peek().is_some() {
            edit_mode.set(None);
        }
    }));
    use_context_provider(|| crate::cad_presentation::CaseTransientView(case_transient));
    let viewport_bridge = boardstudio_web_ui_shared::viewport_3d::use_viewport_3d_bridge();
    use_context_provider(|| viewport_bridge);
    let instance_scope_pending = !use_case_instance_current(store, store.instance_selection)();

    let on_show_mechanical_finding = runtime.with_model(|model| {
        on_show_mechanical_finding_handler(store, scope.clone(), model, case_state.selection())
    });
    let mechanical_settings = use_mechanical_settings(case_state, on_show_mechanical_finding);
    let settings_slot =
        boardstudio_web_ui_model::state::use_reactive_slot_eq(mechanical_settings.clone());
    use_context_provider(|| crate::mechanical_settings::MechanicalSettingsSlot(settings_slot));
    // Single `CaseActions` compute for this workspace render. The slot fans
    // it out to `CaseBuildReadinessCard`, `CaseBuildOutputCard` and
    // `CasePanel` through `use_reactive_slot_eq` (reactive on Live preview
    // toggles and `current_scene` swaps — never a frozen
    // `use_context_provider` snapshot). NEVER read `CaseActionsSlot` in this
    // component (the provider): pass the local `case_actions` value directly.
    let case_actions =
        crate::cad_presentation::compute_case_actions(mechanical_settings.generation_ready);
    let actions_slot = boardstudio_web_ui_model::state::use_reactive_slot_eq(case_actions.clone());
    use_context_provider(|| crate::cad_presentation::CaseActionsSlot(actions_slot));

    let selection = case_state.selection();
    let scene = scope
        .as_ref()
        .and_then(|s| workspace_display_scene(runtime.cad_scene(), s));
    let layer = scope
        .as_ref()
        .map(|view_scope| selection.layer_id(view_scope))
        .unwrap_or_default();
    let selected_context = adapter.selected_context;
    let selected_breadcrumb = use_memo({
        let runtime = runtime.clone();
        move || {
            let scope = (store.scope)().or_else(|| runtime.scope())?;
            let context = selected_context.read();
            let selected = context
                .as_ref()
                .filter(|selected| selected.scope == scope)?;
            // Selection can change before the tree adapter retires its context.
            drop(store.selection.read());
            let _ = (store.snapshot_meta)();
            runtime.with_model(|model| {
                selected_part_summary(model, Some(selected)).map(|summary| summary.breadcrumb)
            })
        }
    })();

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
            "[aria-label='Construction']",
            false,
        );
    });
    let objects_view = runtime.with_model(|model| {
        objects(ObjectsInput {
            model,
            scope: scope.clone(),
            instance_scope_pending,
            scene: scene.clone(),
            selected_context: adapter.selected_context,
            selected_layer_id: layer.clone(),
            case_selection: selection,
            expanded: case_state.tree_expanded(),
            on_action,
            on_select: actions.select_tree,
            on_display,
            on_open_settings,
        })
    });
    let generated = mechanical_settings.is_generated();
    let active_display_layer = scope.as_ref().and_then(|scope| {
        let id = layer.as_str();
        let valid = id == "pcb"
            || scene.as_ref().is_some_and(|s| {
                s.is_exact()
                    && s.scope == *scope
                    && (s.mechanical.as_ref().is_some_and(|a| {
                        a.stack.iter().any(|l| l.id == id)
                            || (id == "gaskets" && !a.gasket_supports.is_empty())
                    }) || (id.starts_with("gasket:")
                        && s.result.bodies.iter().any(|b| b.id == id)))
            });
        (generated && !id.is_empty() && valid).then(|| (scope.clone(), id.to_owned()))
    });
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
            if let Some(breadcrumb) = selected_breadcrumb.as_ref() {
                p { class: "od-hint", "aria-label": "Current selection", "{breadcrumb}" }
            }
            if !instance_scope_pending {
                if let Some(inst) = physical_proj.case_instance.clone() {
                    boardstudio_web_ui_shared::inspector_primitives::PanelAccordion {
                        title: "Assembly setup".to_owned(),
                        aria_label: "Physical assembly".to_owned(),
                        default_open: false,
                        AssemblySetupBody { physical_proj: physical_proj.clone(), inst }
                        if let Some(fb) = physical_proj.feedback.clone() {
                            p { class: "od-hint", role: "status", "{fb}" }
                        }
                    }
                } else if let Some(fb) = physical_proj.feedback.clone() {
                    section { class: "od-panel-section", "aria-label": "Physical assembly",
                        p { class: "od-hint", role: "status", "{fb}" }
                    }
                }
                MechanicalSettings {}
                if generated && active_display_layer.is_some() {
                    boardstudio_web_ui_shared::inspector_primitives::PanelSection {
                        title: "Part appearance".to_owned(),
                        TextField { id: format!("case-part-colour-{}", dioxus::core::current_scope_id().0), label: "Colour".to_owned(), r#type: InputType::Color, aria_label: "Part colour", value: color,
                            oninput: move |e: FormEvent| if let Some((s, id)) = &adl_c { on_display.call(DisplayRequest { target_scope: s.clone(), id: id.clone(), action: DisplayAction::SetColor(e.value()) }); } }
                        Button { variant: ButtonVariant::Secondary, class: "justify-self-start",
                            onclick: move |_| if let Some((s, id)) = &adl_r { on_display.call(DisplayRequest { target_scope: s.clone(), id: id.clone(), action: DisplayAction::ResetColor }); }, "Reset colour" }
                        ToggleField { label: "Visible".to_owned(), checked: visible,
                            on_commit: move |_| if let Some((s, id)) = &adl_v { on_display.call(DisplayRequest { target_scope: s.clone(), id: id.clone(), action: DisplayAction::ToggleVisibility }); } }
                    }
                }
            }
        }
    };
    let diag_findings = mechanical_settings
        .scene
        .as_ref()
        .map(|s| s.findings.clone())
        .unwrap_or_else(|| Rc::from([]));
    let edit_groups: Vec<usize> = {
        let mut groups = Vec::new();
        if let Some(config) = mechanical_settings.configuration()
            && let Some(mech_scene) = mechanical_settings.scene.as_ref()
        {
            if config.mount == boardstudio_model::model::MechanicalMount::Gasket
                && !mech_scene.gasket_supports.is_empty()
            {
                groups.push(0);
            }
            if !mech_scene.suggested_mounts.is_empty()
                || !mech_scene.hardware_mounts.is_empty()
                || mech_scene
                    .assembly
                    .as_ref()
                    .is_some_and(|assembly| !assembly.magnetic_rails.is_empty())
            {
                groups.push(1);
            }
            if config.internal_gasket.is_some() || config.battery.is_some() {
                groups.push(2);
            }
        }
        groups
    };
    let canvas_view = if instance_scope_pending {
        rsx! { p { role: "status", "Selecting physical assembly…" } }
    } else {
        rsx! {
            div { class: "relative flex h-full min-h-0 flex-1 flex-col",
                crate::cad_presentation::CasePanel { show_inline_controls: guide.active }
                if diagnostics_open() {
                    div {
                        class: "absolute bottom-14 left-3 z-20 max-h-[min(60vh,480px)] w-[min(420px,calc(100%-24px))] overflow-auto rounded-xl border border-border bg-card p-3 shadow-lg",
                        role: "dialog",
                        aria_label: "Mechanical diagnostics",
                        div { class: "mb-2 flex items-center justify-between gap-2",
                            span { class: "text-xs font-semibold tracking-wide text-muted-foreground uppercase", "Mechanical diagnostics" }
                            Button { variant: ButtonVariant::Ghost, size: boardstudio_web_ui_shared::ui::button::ButtonSize::Sm,
                                onclick: move |_| diagnostics_open.set(false), "Close" }
                        }
                        crate::mechanical_settings::MechanicalDiagnosticsPopup {
                            on_show_finding: on_show_mechanical_finding,
                        }
                    }
                }
            }
        }
    };
    // Generation/export controls share the workspace-computed `CasePanel` action
    // state (no duplicate generation effects) and stay hidden while the
    // assembly is still resolving.
    let case_dock_view = crate::cad_presentation::use_case_tool_dock(
        !instance_scope_pending && !guide.active,
        case_actions.as_ref(),
        &edit_groups,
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
    // Memoized so unrelated workspace re-renders (camera, transient view)
    // reuse the finding list while the accepted snapshot is unchanged.
    let presented = use_memo(use_reactive((&snapshot,), move |(snapshot,)| {
        snapshot
            .as_ref()
            .map(|snap| presented_findings(&snap.scene.findings, &snap.document))
            .unwrap_or_default()
    }))();
    // Merge mechanical diagnostics into the bottom-left warnings pill.
    let base_footer = StatusFooter::from_findings(&presented);
    let (diag_errors, diag_warnings) =
        diag_findings
            .iter()
            .fold((0_usize, 0_usize), |(e, w), f| match f.severity {
                boardstudio_model::model::Severity::Error => (e + 1, w),
                boardstudio_model::model::Severity::Warning => (e, w + 1),
                boardstudio_model::model::Severity::Info => (e, w),
            });
    let findings_errors = base_footer.errors.max(diag_errors);
    let findings_warnings = base_footer.warnings.max(diag_warnings);
    let findings_detail = diag_findings
        .first()
        .map_or(base_footer.detail, |first| first.message.clone());
    let on_review_findings = use_callback(move |()| {
        diagnostics_open.set(!diagnostics_open());
    });
    let status = rsx! {
        CanvasBottomDock {
            findings_errors,
            findings_warnings,
            findings_detail,
            on_review_findings: Some(on_review_findings),
        }
    };

    let _ = status;

    rsx! {
        WorkspaceChrome {
            workspace: Workspace::Case,
            panel_tabs: WorkspacePanelTabs::for_workspace(Workspace::Case),
            objects: objects_view,
            inspector: inspector_view,
            tool_dock: case_dock_view,
            canvas: canvas_view,
            guide,
        }
    }
}

#[cfg(test)]
thread_local! {
    pub(crate) static WORKSPACE_RENDERS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(crate) fn use_case_instance_current(
    store: AppStore,
    instance_selection: crate::InstanceSelection,
) -> Memo<bool> {
    let runtime = store.runtime();
    use_memo(move || {
        let _ = (store.scope)();
        let _ = (store.snapshot_meta)();
        runtime.with_model(|model| instance_selection.is_current(model))
    })
}

fn workspace_display_scene(scene: Option<Rc<CadScene>>, scope: &Scope) -> Option<Rc<CadScene>> {
    scene.filter(|s| {
        crate::case_generation_lifecycle::same_owner_completed_scene_for_display(
            s.fidelity, &s.scope, scope,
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
    use_callback(move |finding_id: String| {
        let Some(scope) = captured_scope.as_ref() else {
            return;
        };
        // Read-only projection: clone only the accepted snapshot, not the
        // whole `ReadModel`.
        let Some(snapshot) = runtime.with_model(|model| {
            if runtime.scope().as_ref() != Some(scope) || !instance_selection.is_current(model) {
                return None;
            }
            model
                .accepted
                .as_ref()
                .filter(|current| {
                    Some(current.token) == captured_token
                        && Some(current.document.revision) == captured_revision
                })
                .cloned()
        }) else {
            return;
        };
        let (token, revision) = (snapshot.token, snapshot.document.revision);
        let resolution = boardstudio_web_runtime::captured_case::try_resolved_mechanical_cached(
            &snapshot, scope,
        );
        let scene = runtime
            .cad_scene()
            .filter(|scene| &scene.scope == scope && Some(scene.token) == captured_token);
        let assembly = resolution
            .as_ref()
            .map(|(assembly, _)| assembly.as_ref())
            .or_else(|| scene.as_ref().and_then(|scene| scene.mechanical.as_deref()));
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
        } else if code == "closure-land"
            || ((code.starts_with("process:mount-") || code == "mount-geometry")
                && configuration.is_some_and(|config| {
                    config
                        .active_closure_mounts()
                        .any(|mount| target(&mount.id))
                }))
        {
            Some("[data-case-finding='closure']")
        } else if code == "plate-mount-land"
            || ((code.starts_with("process:mount-") || code == "mount-geometry")
                && configuration
                    .is_some_and(|config| config.mounts.iter().any(|mount| target(&mount.id))))
        {
            Some("[data-case-finding='suspension']")
        } else if matches!(
            code.split(':').next(),
            Some(
                "parting-seam"
                    | "plate-mount-head-clearance"
                    | "gasket-rigid-frame"
                    | "gasket-travel"
                    | "fr4-integrated-frame"
                    | "gasket-layout"
            )
        ) {
            Some("[aria-label='Construction']")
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
