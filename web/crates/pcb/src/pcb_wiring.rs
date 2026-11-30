//! PCB wiring controls and accepted board-plan edits.
//!
//! The inspector is one declarative component: every control commits a
//! plain board/part edit synchronously through `Runtime::commit`, and each
//! resolver revalidates against the accepted document it receives.
use boardstudio_application::{AcceptedSnapshot, EditResolver, Scope, SnapshotToken};
use boardstudio_core_mechanical::electrical::{ElectricalMode, ElectricalPlan};

/// Shared bordered card wrapper for the wiring detail groups.
pub(crate) const WIRING_CARD_CLS: &str = "mt-2.5 pt-0.5 border-t border-border [&_ul]:grid [&_ul]:gap-[7px] [&_ul]:my-2 [&_ul]:p-0 [&_ul]:list-none [&_li]:flex [&_li]:justify-between [&_li]:gap-2 [&_li]:text-xs";
use boardstudio_model::model::{Board, Net, PartDefinition, PartKind, ProjectDoc};
use boardstudio_web_ui_model::{
    AppStore, PtrArc, PtrRc, Workspace, ZMK_TARGET_VERSION, tree, use_app_store,
};
use boardstudio_web_ui_shared::inspector_fields::{InspectorSection, TOUCH_CLS};
use boardstudio_web_ui_shared::inspector_primitives::{
    ChoiceRow, DisclosureCard, FindingCard, RelationCard, RelationLine, SectionHeading,
    StatusBadgeTone, SummaryCard, SummaryLine,
};
use boardstudio_web_ui_shared::ui::alert::{Alert, AlertVariant};
use boardstudio_web_ui_shared::ui::button::{Button, ButtonVariant};
use boardstudio_web_ui_shared::ui::spinner::Spinner;
use dioxus::prelude::*;

pub use boardstudio_web_ui_model::wiring::{
    PcbWiringResolution, PcbWiringSource, WiringPlanIdentity,
};

mod connections;
mod mode;
mod part_connections;
mod part_input_projection;
mod part_input_settings;
mod pins;
use crate::runtime::Runtime;
pub(crate) use mode::{current_plan_for, ready_snapshot};
use part_connections::PartNetIntent;
pub use part_input_settings::{PartInputEditRequest, PartInputIntent};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PartNetEditAction {
    AssignPads {
        pad_ids: Vec<String>,
        net_id: Option<String>,
    },
    CreateNet {
        name: String,
    },
}

/// One part-net edit bound to the rendered snapshot/scope/selection identity;
/// the handler verifies currency before and after async generator classification,
/// and the resolver revalidates the definition against the accepted document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartNetEditRequest {
    pub ui_scope: Scope,
    pub board_id: String,
    pub part_id: String,
    pub definition_id: String,
    pub generator_source: Option<String>,
    pub token: SnapshotToken,
    pub revision: u64,
    pub action: PartNetEditAction,
}

/// A synchronous edit may land only while the PCB workspace and its physical
/// instance selection are still the ones the inspector rendered for.
fn guard_current(store: AppStore, runtime: &Runtime) -> bool {
    (store.workspace)() == Workspace::Pcb && store.instance_selection.is_current(&runtime.model())
}

/// The accepted snapshot when it still matches the rendered wiring source.
fn current_snapshot(runtime: &Runtime, source: &PcbWiringSource) -> Option<AcceptedSnapshot> {
    let (snapshot, live) = mode::pcb_source(runtime)?;
    (live.identity == source.identity && live.ui_scope == source.ui_scope).then_some(snapshot)
}

#[derive(Props, Clone, PartialEq)]
pub struct PcbWiringInspectorProps {
    pub source: PcbWiringSource,
    pub resolution: PcbWiringResolution,
    pub on_choose_controller: EventHandler<()>,
    pub on_edit_board_wiring: EventHandler<()>,
}

#[component]
pub fn PcbWiringInspector(props: PcbWiringInspectorProps) -> Element {
    let store = use_app_store();
    let wiring = use_context::<SharedPcbWiring>();
    let board_failure =
        boardstudio_web_ui_shared::scoped_commit::use_scoped_commit(store.runtime());
    let remap_feedback = use_signal(|| None::<(String, Result<(), String>)>);

    let source = &props.source;
    let document = &source.document;
    let Some(board) = document
        .boards
        .iter()
        .find(|board| board.id == source.identity.scope.board_id)
    else {
        return rsx! {
            div { class: "od-panel-stack", role: "status",
                section { class: "od-panel-section",
                    SectionHeading { title: "Auto-wiring".to_owned() }
                    p { class: "od-hint", "The selected board wiring is unavailable." }
                }
            }
        };
    };
    let active_part = source.active_part_id.as_deref().and_then(|part_id| {
        document
            .parts
            .iter()
            .find(|part| part.id == part_id && board.part_ids.contains(&part.id))
    });
    let active_kind = active_part.and_then(|part| definition(document, &part.definition_id));
    let selected_part_section = match (active_part, active_kind) {
        (Some(_), Some(def)) if matches!(&def.kind, PartKind::Controller) => None,
        (Some(_), Some(def)) if matches!(&def.kind, PartKind::Switch) => Some(
            part_input_settings::switch_section(&props.source, props.on_edit_board_wiring),
        ),
        (Some(_), Some(_)) => Some(rsx! {
            part_input_settings::PartSection {
                source: props.source.clone(),
                editable: mode::pcb_source(&store.runtime()).is_some(),
                on_clear: Some(props.on_edit_board_wiring),
            }
        }),
        _ => None,
    };

    rsx! {
        BoardWiring {
            inspector: props.clone(),
            on_resolve: wiring.on_resolve,
            board_failure,
            remap_feedback,
            selected_part_section,
            show_position: active_part.is_some(),
        }
    }
}

fn definition<'a>(document: &'a ProjectDoc, definition_id: &str) -> Option<&'a PartDefinition> {
    document
        .definitions
        .iter()
        .find(|definition| definition.id == definition_id)
}

fn board_controller_choices(
    document: &ProjectDoc,
    board: &boardstudio_model::model::Board,
) -> Vec<(String, String, String)> {
    board
        .part_ids
        .iter()
        .filter_map(|part_id| {
            let part = document.parts.iter().find(|part| part.id == *part_id)?;
            let definition = definition(document, &part.definition_id)?;
            let candidate = matches!(&definition.kind, PartKind::Controller)
                || definition
                    .generator
                    .as_ref()
                    .is_some_and(|generator| generator.source.contains("/mcu_"));
            candidate.then(|| {
                (
                    part.id.clone(),
                    format!("{} · {}", part.reference, definition.name),
                    definition.name.clone(),
                )
            })
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NetCategory {
    All,
    Matrix,
    Power,
    Peripherals,
}

fn classify_net(name: &str) -> NetCategory {
    let upper = name.to_ascii_uppercase();
    if upper.starts_with("ROW")
        || upper.contains("_ROW")
        || upper.starts_with("COL")
        || upper.contains("_COL")
    {
        NetCategory::Matrix
    } else if matches!(
        upper.as_str(),
        "GND" | "VCC" | "VDD" | "3V3" | "5V" | "VBUS" | "RAW" | "VBAT" | "B+" | "B-"
    ) || upper.starts_with("GND")
        || upper.starts_with("VCC")
        || upper.starts_with("3V3")
        || upper.starts_with("BAT")
    {
        NetCategory::Power
    } else {
        NetCategory::Peripherals
    }
}

#[component]
fn BoardWiring(
    inspector: PcbWiringInspectorProps,
    on_resolve: Callback<()>,
    board_failure: boardstudio_web_ui_shared::scoped_commit::ScopedCommit,
    mut remap_feedback: Signal<Option<(String, Result<(), String>)>>,
    selected_part_section: Option<Element>,
    show_position: bool,
) -> Element {
    let props = &inspector;
    let store = use_app_store();
    let source = props.source.clone();
    let document = &props.source.document;
    let board_id = props.source.identity.scope.board_id.clone();
    let matching_plan = mode::current_plan_for(&props.resolution, &props.source.identity);
    let commit = {
        let source = source.clone();
        let board_failure = board_failure.clone();
        move |label: &'static str, resolver: EditResolver| {
            let runtime = store.runtime();
            board_failure.commit_if(
                label,
                None,
                || guard_current(store, &runtime) && current_snapshot(&runtime, &source).is_some(),
                || resolver,
            );
        }
    };
    let on_pin = use_callback({
        let commit = commit.clone();
        let board_id = board_id.clone();
        let document = props.source.document.clone();
        let plan = matching_plan.clone();
        move |(assignment_id, pin): (String, Option<String>)| {
            let Some(plan) = &plan else { return };
            if pins::pin_edit_is_available(
                &document,
                plan,
                &board_id,
                &assignment_id,
                pin.as_deref(),
            ) {
                commit(
                    "pcb-wiring-pins",
                    pins::pins_resolver(board_id.clone(), assignment_id, pin),
                );
            }
        }
    });
    let document_key = PtrArc(document.clone());
    let controller_choices = use_memo(use_reactive(
        (&document_key, &board_id),
        |(document, board_id)| {
            document
                .boards
                .iter()
                .find(|board| board.id == board_id)
                .map(|board| board_controller_choices(&document, board))
                .unwrap_or_default()
        },
    ));
    let mut board_source = props.source.clone();
    board_source.active_part_id = None;
    board_source.ui_scope = board_source.identity.scope.clone();
    let Some(board) = document.boards.iter().find(|board| board.id == board_id) else {
        return rsx! {};
    };
    let configuration = document.hardware.as_ref().and_then(|hardware| {
        hardware
            .boards
            .iter()
            .find(|configuration| configuration.board_id == board.id)
    });
    let controller_choices = controller_choices.read();
    let plan = matching_plan.as_deref();
    let notice = wiring_resolution_notice(&props.resolution, &props.source.identity);
    let pending = matches!(notice, WiringResolutionNotice::Pending);
    let mode = mode::board_mode(document, &board_id);
    let chosen_controller_id = configuration
        .and_then(|item| item.controller_part_id.as_deref())
        .or_else(|| plan.and_then(|plan| plan.controller_part_id.as_deref()))
        .filter(|id| {
            controller_choices
                .iter()
                .any(|(choice, _, _)| choice == *id)
        });
    let controller_label = chosen_controller_id
        .and_then(|id| {
            controller_choices
                .iter()
                .find(|(choice, _, _)| choice == id)
                .map(|(_, full, _)| full.as_str())
        })
        .unwrap_or("No controller placed");
    let controller_short = chosen_controller_id
        .and_then(|id| {
            controller_choices
                .iter()
                .find(|(choice, _, _)| choice == id)
                .map(|(_, _, short)| short.as_str())
        })
        .unwrap_or("No controller");
    let used_pins = plan.map(used_pins).unwrap_or_default();
    let free_pins = plan.map(|plan| plan.free_pins.as_slice()).unwrap_or(&[]);
    let existing_connections =
        plan.and_then(|plan| connections::existing_connection_review(&props.source.document, plan));
    let existing_names = existing_connections
        .as_ref()
        .map(|review| review.names().join(", "))
        .unwrap_or_default();
    let handoff = configuration.and_then(|item| item.protected_handoff.clone());
    let apply_enabled = mode::apply_plan(&props.source, &props.resolution, false).is_some();
    let on_choose_controller = props.on_choose_controller;
    let board_failure_message = board_failure.error();
    let remap = remap_feedback().filter(|(id, _)| *id == board_id);
    let diag_count = plan.map_or(0, |p| p.diagnostics.len());
    let error_count = plan.map_or(0, |p| {
        p.diagnostics
            .iter()
            .filter(|d| d.severity == "error")
            .count()
    });
    let (status_badge, status_tone) = if chosen_controller_id.is_none() {
        ("Controller needed".to_owned(), StatusBadgeTone::Warn)
    } else if error_count > 0 {
        (
            format!(
                "{error_count} {}",
                if error_count == 1 { "error" } else { "errors" }
            ),
            StatusBadgeTone::Blocked,
        )
    } else if diag_count > 0 {
        (
            format!(
                "{diag_count} {}",
                if diag_count == 1 {
                    "warning"
                } else {
                    "warnings"
                }
            ),
            StatusBadgeTone::Warn,
        )
    } else if apply_enabled {
        ("Pending apply".to_owned(), StatusBadgeTone::Warn)
    } else if plan.is_some() {
        ("Auto-mapped".to_owned(), StatusBadgeTone::Ready)
    } else {
        ("Resolving…".to_owned(), StatusBadgeTone::Neutral)
    };
    let summary_subtitle = if chosen_controller_id.is_none() {
        "Place a controller to map matrix rows, columns, and peripherals automatically.".to_owned()
    } else if diag_count > 0 || apply_enabled {
        "Most connections are mapped automatically. Only the items below need a decision."
            .to_owned()
    } else {
        "All matrix rows, columns, and peripherals are mapped to controller pins.".to_owned()
    };
    let resolved_doc = store.resolved_document.read();
    let count_document = resolved_doc.as_deref().unwrap_or(document.as_ref());
    let board_part_ids = count_document
        .boards
        .iter()
        .find(|board| board.id == board_id)
        .map(|board| board.part_ids.iter().map(String::as_str).collect())
        .unwrap_or_default();
    let key_count: u64 = tree::visible_matrices(count_document, &board_id, &board_part_ids)
        .into_iter()
        .map(tree::matrix_key_count)
        .sum();
    let firmware_ready = chosen_controller_id.is_some() && plan.is_some() && error_count == 0;
    let mut workspace_signal = store.workspace;

    rsx! {
        div { class: "od-panel-stack", aria_label: "Electrical wiring",
            SummaryCard {
                title: "Auto-wiring".to_owned(),
                badge: status_badge,
                badge_tone: status_tone,
                subtitle: summary_subtitle,
                class: "mb-1".to_owned(),
                SummaryLine {
                    label: "Controller".to_owned(),
                    value: controller_label.to_owned(),
                }
                SummaryLine {
                    label: "Wiring mode".to_owned(),
                    value: mode_display_label(mode).to_owned(),
                }
                if plan.is_some() && chosen_controller_id.is_some() {
                    SummaryLine {
                        label: "Pin budget".to_owned(),
                        value: format!("{} used · {} free", used_pins.len(), free_pins.len()),
                    }
                }
                Button {
                    variant: ButtonVariant::Secondary,
                    button_type: "button",
                    class: "mt-2 justify-self-start",
                    onclick: move |_| on_choose_controller.call(()),
                    if chosen_controller_id.is_some() { "Change controller" } else { "Add controller" }
                }
            }

            section { class: "od-panel-section",
                SectionHeading { title: "Wiring mode".to_owned() }
                ChoiceRow::<ElectricalMode> {
                    aria_label: "Wiring mode".to_owned(),
                    value: mode,
                    disabled: matching_plan.is_none(),
                    options: vec![
                        (ElectricalMode::Matrix, "Matrix".to_owned()),
                        (ElectricalMode::Direct, "Direct".to_owned()),
                    ],
                    on_select: {
                        let commit = commit.clone();
                        let board_id = board_id.clone();
                        let enabled = matching_plan.is_some();
                        move |next_mode| {
                            if enabled && next_mode != mode {
                                commit("pcb-wiring-mode", mode::mode_resolver(board_id.clone(), next_mode));
                            }
                        }
                    },
                }
                p { class: "od-hint",
                    "Matrix maps rows and columns automatically. Direct assigns one pin per key."
                }
            }

            section { class: "od-panel-section",
                SectionHeading {
                    title: "Action & diagnostics".to_owned(),
                    badge: (diag_count > 0).then(|| diag_count.to_string()),
                    badge_tone: if error_count > 0 { StatusBadgeTone::Blocked } else { StatusBadgeTone::Warn },
                }
                div { class: "flex flex-wrap gap-2",
                    if apply_enabled {
                        Button {
                            variant: ButtonVariant::Default,
                            button_type: "button",
                            class: TOUCH_CLS,
                            onclick: {
                                let commit = commit.clone();
                                let board_id = board_id.clone();
                                let plan = matching_plan.clone();
                                move |_| if let Some(plan) = &plan {
                                    commit("pcb-wiring-apply", mode::apply_resolver(board_id.clone(), (**plan).clone(), None));
                                }
                            },
                            "Apply wiring"
                        }
                    }
                    Button {
                        variant: if apply_enabled { ButtonVariant::Secondary } else { ButtonVariant::Default },
                        button_type: "button",
                        class: TOUCH_CLS,
                        disabled: pending || controller_choices.is_empty(),
                        onclick: move |_| on_resolve.call(()),
                        if pending {
                            "Resolving…"
                        } else if apply_enabled {
                            "Re-resolve"
                        } else {
                            "Auto-resolve wiring"
                        }
                    }
                }
                if let Some(message) = &board_failure_message {
                    Alert { variant: AlertVariant::Destructive, "{message}" }
                }
                match &notice {
                    WiringResolutionNotice::Pending => rsx! {
                        p { class: "od-hint flex items-center gap-1.5", role: "status", Spinner {} "Resolving wiring…" }
                    },
                    WiringResolutionNotice::Failed(error) => rsx! {
                        Alert { variant: AlertVariant::Destructive, "{error}" }
                    },
                    WiringResolutionNotice::Waiting if plan.is_none() => rsx! {
                        p { class: "od-hint", role: "status", "Waiting for a current wiring plan." }
                    },
                    WiringResolutionNotice::Waiting => rsx! {},
                }
                if let Some(plan) = plan.filter(|plan| !plan.diagnostics.is_empty()) {
                    {
                        let visible_count = plan.diagnostics.len().min(3);
                        let overflow_count = plan.diagnostics.len().saturating_sub(visible_count);
                        rsx! {
                            div { class: "grid gap-1.5",
                                for (index, diagnostic) in plan.diagnostics.iter().take(visible_count).enumerate() {
                                    FindingCard {
                                        key: "{index}",
                                        title: diagnostic_title(&diagnostic.severity, &diagnostic.message).to_owned(),
                                        message: diagnostic.message.clone(),
                                        is_error: diagnostic.severity == "error",
                                    }
                                }
                            }
                            if overflow_count > 0 {
                                DisclosureCard {
                                    title: if overflow_count == 1 {
                                        "Show 1 more diagnostic".to_owned()
                                    } else {
                                        format!("Show {overflow_count} more diagnostics")
                                    },
                                    default_open: false,
                                    div { class: "grid gap-1.5",
                                        for (index, diagnostic) in plan.diagnostics.iter().skip(visible_count).enumerate() {
                                            FindingCard {
                                                key: "more-{index}",
                                                title: diagnostic_title(&diagnostic.severity, &diagnostic.message).to_owned(),
                                                message: diagnostic.message.clone(),
                                                is_error: diagnostic.severity == "error",
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                if let Some(review) = &existing_connections {
                    div { class: "grid gap-1.5 rounded-lg border border-border bg-muted p-2.5 text-xs",
                        strong { "Review existing connections" }
                        p { class: "od-hint",
                            "{review.pin_count} pin connections already belong to {existing_names}. Switching them to automatic wiring replaces those assignments."
                        }
                        Button {
                            variant: ButtonVariant::Secondary,
                            button_type: "button",
                            class: "justify-self-start {TOUCH_CLS}",
                            disabled: matching_plan.is_none(),
                            onclick: {
                                let commit = commit.clone();
                                let board_id = board_id.clone();
                                let plan = matching_plan.clone();
                                let review = review.clone();
                                move |_| if let Some(plan) = &plan {
                                    commit("pcb-wiring-apply", mode::apply_resolver(board_id.clone(), (**plan).clone(), Some(review.clone())));
                                }
                            },
                            "Use automatic wiring"
                        }
                    }
                }
                if handoff.is_some() || remap.is_some() {
                    div { class: "grid gap-1.5 rounded-lg border border-border bg-muted p-2.5 text-xs", aria_label: "Protected handoff",
                        strong { "Protected handoff" }
                        if let Some(handoff) = &handoff {
                            p { class: "od-hint", "Pins protected by PCB handoff at revision {handoff.revision}." }
                            InspectorSection { default_open: false, title: "Review PCB remap",
                                p { class: "od-hint", "Changing a protected assignment creates a new hardware revision." }
                                Button {
                                    variant: ButtonVariant::Secondary,
                                    class: TOUCH_CLS,
                                    onclick: {
                                        let source = source.clone();
                                        let fingerprint = handoff.fingerprint.clone();
                                        let board_id = board_id.clone();
                                        move |_| {
                                            let runtime = store.runtime();
                                            let Some(snapshot) = current_snapshot(&runtime, &source)
                                                .filter(|_| guard_current(store, &runtime))
                                            else {
                                                return;
                                            };
                                            let result = runtime
                                                .review_electrical_remap(
                                                    snapshot.document.revision,
                                                    board_id.clone(),
                                                    fingerprint.clone(),
                                                )
                                                .map(|_| ());
                                            remap_feedback.set(Some((board_id.clone(), result)));
                                        }
                                    },
                                    "Start a new PCB revision"
                                }
                            }
                        }
                        if let Some((_, result)) = &remap {
                            match result {
                                Ok(()) => rsx! { p { class: "od-hint", role: "status", "New PCB revision started. Regenerate PCB and firmware before export." } },
                                Err(message) => rsx! { Alert { variant: AlertVariant::Destructive, "{message}" } },
                            }
                        }
                    }
                }
            }

            if let Some(part_section) = selected_part_section {
                {part_section}
            }
            if show_position {
                section { class: "od-panel-section",
                    SectionHeading { title: "Position".to_owned() }
                    boardstudio_web_ui_shared::position_inspector::PositionInspector {}
                }
            }

            if let Some(plan) = matching_plan.clone() {
                BoardPinOverrides { source: board_source, plan: PtrRc(plan), on_pin }
            }

            section { class: "od-panel-section",
                SectionHeading { title: "Firmware hardware".to_owned() }
                SummaryCard {
                    title: ZMK_TARGET_VERSION.to_owned(),
                    badge: if firmware_ready { "Ready".to_owned() } else { "Needs wiring".to_owned() },
                    badge_tone: if firmware_ready { StatusBadgeTone::Ready } else { StatusBadgeTone::Warn },
                    subtitle: if firmware_ready {
                        format!("{key_count} keys · {controller_short} · hardware ready")
                    } else {
                        "Place a controller and resolve wiring to prepare firmware handoff.".to_owned()
                    },
                    class: "mb-0".to_owned(),
                    Button {
                        variant: ButtonVariant::Secondary,
                        button_type: "button",
                        class: "mt-2 justify-self-start",
                        onclick: move |_| workspace_signal.set(Workspace::Keymap),
                        "Open Keymap"
                    }
                }
            }
        }
    }
}

// Feedback and part selection do not change the accepted plan's pin groups.
#[component]
fn BoardPinOverrides(
    source: PcbWiringSource,
    plan: PtrRc<ElectricalPlan>,
    on_pin: EventHandler<(String, Option<String>)>,
) -> Element {
    let pin_rows = pins::assignments(&source, &plan);
    let locked_count = pin_rows.iter().filter(|row| row.locked).count();
    let assignment_groups = pins::group_assignments(&pin_rows);
    let plan = &*plan;
    rsx! {
        section { class: "od-panel-section",
            SectionHeading { title: "Pin overrides".to_owned() }
            DisclosureCard {
                title: format!("Locked pins ({locked_count})"),
                default_open: false,
                if plan.mode == ElectricalMode::Matrix {
                    {pins::assignment_group("Row pins", &assignment_groups.rows, plan, on_pin)}
                    {pins::assignment_group("Column pins", &assignment_groups.columns, plan, on_pin)}
                    {pins::assignment_group("Peripheral pins", &assignment_groups.other, plan, on_pin)}
                } else {
                    for row in assignment_groups.other.iter() {
                        {pins::assignment_row(row, plan, on_pin)}
                    }
                }
                if pin_rows.is_empty() {
                    p { class: "od-hint", "Resolve the board to inspect controller, matrix, and peripheral pin locks." }
                } else {
                    p { class: "od-hint", "Locked pins are preserved when you re-resolve the matrix." }
                }
            }
        }
    }
}

pub(crate) fn resolve_selected_net<'a>(
    document: &'a ProjectDoc,
    board: &Board,
    preview_nets: &'a [Net],
    id: &str,
) -> Option<&'a Net> {
    document
        .nets
        .iter()
        .find(|net| net.id == id && part_connections::net_on_board(net, board))
        .or_else(|| preview_nets.iter().find(|net| net.id == id))
}

/// Dedicated `PCB > Nets` panel: filterable interactive net list + controller pin budget.
#[component]
pub fn PcbNetsPanel(
    source: Option<PcbWiringSource>,
    resolution: PcbWiringResolution,
    selected_net: Option<Net>,
    on_select_net: EventHandler<Option<String>>,
) -> Element {
    let mut filter = use_signal(|| NetCategory::All);
    let clear_net = use_callback(move |()| on_select_net.call(None));
    let Some(source) = source else {
        return rsx! {
            div { class: "od-panel-stack",
                section { class: "od-panel-section",
                    SectionHeading { title: "Net list".to_owned() }
                    p { class: "od-hint", "Board wiring data is unavailable." }
                }
            }
        };
    };
    let document = &source.document;
    let board_id = &source.identity.scope.board_id;
    let Some(board) = document.boards.iter().find(|b| &b.id == board_id) else {
        return rsx! {};
    };
    let matching_plan = mode::current_plan_for(&resolution, &source.identity);
    let plan = matching_plan.as_deref();
    let mode = mode::board_mode(document, board_id);
    let applied_nets = part_connections::board_nets(document, board);
    let is_preview_nets = applied_nets.is_empty();
    let all_nets = if is_preview_nets {
        plan.into_iter().flat_map(|p| p.nets.iter()).collect()
    } else {
        applied_nets
    };
    let total_nets = all_nets.len();
    let active_filter = filter();
    let filtered_nets: Vec<_> = all_nets
        .into_iter()
        .filter(|net| active_filter == NetCategory::All || classify_net(&net.name) == active_filter)
        .collect();
    let active_net_id = selected_net.as_ref().map(|net| net.id.as_str());
    let selected_net_detail = selected_net.as_ref().map(|net| {
        let mut refs: Vec<String> = net
            .pins
            .iter()
            .filter_map(|pin| {
                document
                    .parts
                    .iter()
                    .find(|p| p.id == pin.part_id)
                    .map(|p| p.reference.clone())
            })
            .collect();
        refs.sort();
        refs.dedup();
        let preview = if refs.len() > 4 {
            format!("{} +{} more", refs[..4].join(", "), refs.len() - 4)
        } else if refs.is_empty() {
            format!("{} pins", net.pins.len())
        } else {
            refs.join(", ")
        };
        (net.name.clone(), preview)
    });

    let controller_choices = board_controller_choices(document, board);
    let configuration = document
        .hardware
        .as_ref()
        .and_then(|hw| hw.boards.iter().find(|b| &b.board_id == board_id));
    let chosen_controller_id = configuration
        .and_then(|item| item.controller_part_id.as_deref())
        .or_else(|| plan.and_then(|p| p.controller_part_id.as_deref()))
        .filter(|id| {
            controller_choices
                .iter()
                .any(|(choice, _, _)| choice == *id)
        });
    let (controller_full, controller_short) = chosen_controller_id
        .and_then(|id| {
            controller_choices
                .iter()
                .find(|(choice, _, _)| choice == id)
                .map(|(_, full, short)| (full.clone(), short.clone()))
        })
        .unwrap_or_else(|| ("No controller placed".to_owned(), "Unassigned".to_owned()));
    let used = plan.map(used_pins).map_or(0, |pins| pins.len());
    let free = plan.map_or(0, |p| p.free_pins.len());
    let total_pins = used + free;
    let has_controller = chosen_controller_id.is_some();
    let progress_pct =
        (has_controller && total_pins > 0).then(|| ((used * 100) / total_pins).min(100) as u8);

    rsx! {
        div { class: "od-panel-stack", aria_label: "PCB nets",
            section { class: "od-panel-section",
                SectionHeading {
                    title: "Net list".to_owned(),
                    badge: if is_preview_nets && total_nets > 0 {
                        format!("{total_nets} preview")
                    } else {
                        total_nets.to_string()
                    },
                }
                ChoiceRow::<NetCategory> {
                    aria_label: "Filter nets".to_owned(),
                    value: active_filter,
                    options: vec![
                        (NetCategory::All, "All".to_owned()),
                        (NetCategory::Matrix, "Matrix".to_owned()),
                        (NetCategory::Power, "Power".to_owned()),
                        (NetCategory::Peripherals, "Peripherals".to_owned()),
                    ],
                    on_select: move |next| filter.set(next),
                }
                if filtered_nets.is_empty() {
                    p { class: "od-hint",
                        if total_nets == 0 {
                            "Add a controller and apply auto-wiring to populate board nets."
                        } else {
                            "No nets match this filter."
                        }
                    }
                } else {
                    div { class: "grid gap-0.5", role: "list", aria_label: "Board nets",
                        for net in filtered_nets {
                            {
                                let net_id = net.id.clone();
                                let net_name = net.name.clone();
                                let pin_count = net.pins.len();
                                let is_selected = active_net_id == Some(net_id.as_str());
                                let is_power = classify_net(&net_name) == NetCategory::Power;
                                rsx! {
                                    div { key: "{net_id}", class: "min-w-0", role: "listitem",
                                        button {
                                            r#type: "button",
                                            class: if is_selected {
                                                "objects-tree-item od-net-row is-selected"
                                            } else {
                                                "objects-tree-item od-net-row"
                                            },
                                            aria_pressed: is_selected,
                                            onclick: move |_| {
                                                on_select_net.call((!is_selected).then(|| net_id.clone()));
                                            },
                                            span { class: "objects-tree-glyph",
                                                svg {
                                                    view_box: "0 0 24 24",
                                                    fill: "none",
                                                    stroke: "currentColor",
                                                    stroke_width: "1.7",
                                                    stroke_linecap: "round",
                                                    stroke_linejoin: "round",
                                                    "aria-hidden": "true",
                                                    if is_power {
                                                        circle { cx: "12", cy: "12", r: "8" }
                                                        circle { cx: "12", cy: "12", r: "3" }
                                                    } else {
                                                        path { d: "M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71" }
                                                        path { d: "M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71" }
                                                    }
                                                }
                                            }
                                            strong { class: "objects-tree-label", "{net_name}" }
                                            span { class: "objects-tree-meta", "{pin_count} pins" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    p { class: "od-hint", "Select a net to highlight it on the PCB canvas." }
                }
                if let Some((name, parts_summary)) = selected_net_detail {
                    RelationCard {
                        RelationLine {
                            label: name,
                            value: parts_summary,
                            action_label: "Clear",
                            on_action: clear_net,
                        }
                    }
                }
            }

            section { class: "od-panel-section",
                SectionHeading { title: "Pin budget".to_owned() }
                SummaryCard {
                    title: "Controller pinout".to_owned(),
                    badge: controller_short,
                    badge_tone: if has_controller {
                        StatusBadgeTone::Ready
                    } else {
                        StatusBadgeTone::Warn
                    },
                    subtitle: controller_full,
                    progress_percent: progress_pct,
                    class: "mb-0".to_owned(),
                    if has_controller {
                        SummaryLine {
                            label: "Used".to_owned(),
                            value: format!("{used} pins"),
                        }
                        SummaryLine {
                            label: "Free".to_owned(),
                            value: format!("{free} pins"),
                        }
                    } else if used > 0 {
                        SummaryLine {
                            label: "Required".to_owned(),
                            value: format!("{used} pins"),
                        }
                    }
                    SummaryLine {
                        label: "Wiring mode".to_owned(),
                        value: mode_display_label(mode).to_owned(),
                    }
                }
            }
        }
    }
}

fn mode_display_label(mode: ElectricalMode) -> &'static str {
    match mode {
        ElectricalMode::Matrix => "Matrix",
        ElectricalMode::Direct => "Direct",
    }
}

fn diagnostic_title(severity: &str, message: &str) -> &'static str {
    let lower = message.to_ascii_lowercase();
    if lower.contains("controller") {
        "Controller required"
    } else if lower.contains("diode") {
        "Missing diode"
    } else if lower.contains("terminal") {
        "Switch terminals"
    } else if lower.contains("gpio") || lower.contains("pin") {
        "Pin budget"
    } else if lower.contains("ratline") {
        "Unrouted ratlines"
    } else if severity == "error" {
        "Wiring error"
    } else {
        "Wiring warning"
    }
}

fn used_pins(plan: &ElectricalPlan) -> Vec<String> {
    let scan_pins = match plan.mode {
        ElectricalMode::Matrix => plan
            .row_pins
            .iter()
            .chain(plan.column_pins.iter())
            .cloned()
            .collect::<Vec<_>>(),
        ElectricalMode::Direct => plan
            .assignments
            .iter()
            .map(|assignment| assignment.column_pin.clone())
            .collect(),
    };
    scan_pins
        .into_iter()
        .chain(plan.peripheral_terminals.values().cloned())
        .collect()
}

fn part_net_resolver(
    request: PartNetEditRequest,
    is_generator_source: bool,
    seed: u64,
) -> EditResolver {
    mode::replace_document_resolver("pcb-part-net", move |accepted, replacement| {
        let part = replacement
            .parts
            .iter()
            .find(|part| part.id == request.part_id);
        let definition = part.and_then(|part| {
            replacement
                .definitions
                .iter()
                .find(|definition| definition.id == part.definition_id)
        });
        if definition.is_none_or(|definition| {
            definition.id != request.definition_id
                || definition
                    .generator
                    .as_ref()
                    .map(|generator| &generator.source)
                    != request.generator_source.as_ref()
        }) {
            return Err("The part was deleted or its definition changed.".into());
        }
        let intent = match &request.action {
            PartNetEditAction::AssignPads { pad_ids, net_id } => PartNetIntent::AssignPads {
                pad_ids: pad_ids.clone(),
                net_id: net_id.clone(),
            },
            PartNetEditAction::CreateNet { name } => PartNetIntent::CreateNet {
                net_id: fresh_net_id(&accepted.document, seed),
                name: name.clone(),
            },
        };
        *replacement = part_connections::propose(
            &accepted.document,
            &request.board_id,
            &request.part_id,
            is_generator_source,
            intent,
        )?;
        Ok(vec![request.board_id.clone(), request.part_id.clone()])
    })
}

fn fresh_net_id(document: &ProjectDoc, operation: u64) -> String {
    let mut suffix = 0u64;
    loop {
        let id = format!("pcb-net-{operation}-{suffix}");
        if !document.nets.iter().any(|net| net.id == id) {
            return id;
        }
        suffix = suffix.checked_add(1).expect("net identity space exhausted");
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WiringResolutionNotice {
    Pending,
    Failed(String),
    Waiting,
}

pub fn wiring_resolution_notice(
    resolution: &PcbWiringResolution,
    identity: &WiringPlanIdentity,
) -> WiringResolutionNotice {
    match resolution {
        PcbWiringResolution::Pending { identity: owner } if owner == identity => {
            WiringResolutionNotice::Pending
        }
        PcbWiringResolution::Failed {
            identity: owner,
            message,
        } if owner == identity => WiringResolutionNotice::Failed(message.clone()),
        _ => WiringResolutionNotice::Waiting,
    }
}

pub use boardstudio_web_ui_shared::pcb_wiring::{SharedPcbWiring, use_pcb_wiring_shared};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_net_prefers_board_net_then_current_preview_by_id() {
        let board = Board {
            id: "board".into(),
            name: "Board".into(),
            outline_ids: vec![],
            part_ids: vec![],
            net_ids: vec!["shared".into()],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        };
        let net = |id: &str, name: &str| Net {
            id: id.into(),
            name: name.into(),
            pins: vec![],
        };
        let mut document = ProjectDoc::empty("net-selection", "Net selection");
        document.nets = vec![net("shared", "Applied"), net("foreign", "Other board")];
        let preview = [net("shared", "Stale preview"), net("preview", "Preview")];

        assert_eq!(
            resolve_selected_net(&document, &board, &preview, "shared"),
            document.nets.first()
        );
        assert_eq!(
            resolve_selected_net(&document, &board, &preview, "preview"),
            preview.get(1)
        );
        for id in ["Applied", "Preview", "foreign"] {
            assert_eq!(resolve_selected_net(&document, &board, &preview, id), None);
        }
        assert_eq!(
            resolve_selected_net(&document, &board, &[], "preview"),
            None
        );
    }
}
