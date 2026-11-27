//! PCB wiring controls and accepted board-plan edits.
//!
//! The inspector is one declarative component: every control commits a
//! plain board/part edit synchronously through `Runtime::commit`, and each
//! resolver revalidates against the accepted document it receives.
use boardstudio_application::{AcceptedSnapshot, EditResolver, Resolution, Scope, SnapshotToken};
use boardstudio_core_mechanical::electrical::{ElectricalMode, ElectricalPlan};

/// Shared outer section shell for the wiring panels.
pub(crate) const WIRING_SECTION_CLS: &str = "flex flex-1 flex-col min-w-0 min-h-0 text-foreground [&_h2]:mt-0 [&_h2]:mb-2 [&_h2]:text-sm [&_h2]:font-semibold [&_h3]:mt-3 [&_h3]:mb-1.5 [&_h3]:text-[11px] [&_h3]:font-bold [&_h3]:uppercase [&_h3]:tracking-[0.08em] [&_h3]:text-muted-foreground [&_p]:my-1.5 [&_p]:text-xs [&_p]:leading-normal [&_p]:text-muted-foreground";
/// Shared bordered card wrapper for the wiring detail groups.
pub(crate) const WIRING_CARD_CLS: &str = "mt-2.5 pt-0.5 border-t border-border [&_ul]:grid [&_ul]:gap-[7px] [&_ul]:my-2 [&_ul]:p-0 [&_ul]:list-none [&_li]:flex [&_li]:justify-between [&_li]:gap-2 [&_li]:text-xs";
use boardstudio_model::model::{EditOperation, PartDefinition, PartKind, ProjectDoc};
use boardstudio_web_ui_model::{AppStore, Workspace, use_app_store};
use boardstudio_web_ui_shared::inspector_fields::{InspectorSection, SelectField, TOUCH_CLS};
use boardstudio_web_ui_shared::ui::alert::{Alert, AlertVariant};
use boardstudio_web_ui_shared::ui::button::{Button, ButtonVariant};
use boardstudio_web_ui_shared::ui::spinner::Spinner;
use dioxus::prelude::*;

pub use boardstudio_web_ui_model::wiring::{PcbWiringResolution, PcbWiringSource};

mod connections;
mod mode;
mod part_connections;
mod part_input_projection;
mod part_input_settings;
mod pins;
use crate::firmware_position_projection::{self, FirmwarePositionAdmission, admits_edit};
pub use crate::firmware_position_projection::{
    FirmwarePlanIdentity as WiringPlanIdentity, FirmwarePositionFeedbackTarget,
    FirmwarePositionIdentity, FirmwarePositionProjection, PlanLifecycle,
};
use crate::runtime::Runtime;
pub(crate) use mode::ready_snapshot;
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FirmwarePositionEditRequest {
    pub identity: FirmwarePositionIdentity,
    pub key_id: String,
    pub binding: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FirmwarePositionFeedbackState {
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FirmwarePositionFeedback {
    pub target: FirmwarePositionFeedbackTarget,
    pub state: FirmwarePositionFeedbackState,
}

pub fn firmware_position_projection(
    source: &PcbWiringSource,
    resolution: &PcbWiringResolution,
) -> FirmwarePositionProjection {
    let lifecycle = match resolution {
        PcbWiringResolution::Idle => PlanLifecycle::Idle,
        PcbWiringResolution::Pending { identity } => PlanLifecycle::Pending(identity),
        PcbWiringResolution::Current { identity, plan } => PlanLifecycle::Current(identity, plan),
        PcbWiringResolution::Failed { identity, message } => {
            PlanLifecycle::Failed(identity, message)
        }
    };
    firmware_position_projection::project(
        &source.document,
        &source.identity,
        &source.ui_scope,
        lifecycle,
    )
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
    #[props(default)]
    pub board_overview: bool,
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
    let mut firmware_feedback = use_signal(|| None::<FirmwarePositionFeedback>);
    let remap_feedback = use_signal(|| None::<(String, Result<(), String>)>);

    let on_firmware_edit = use_callback(move |request: FirmwarePositionEditRequest| {
        let runtime = store.runtime();
        if !guard_current(store, &runtime) {
            return;
        }
        let Some((snapshot, live)) = mode::pcb_source(&runtime) else {
            return;
        };
        let resolution = (wiring.resolution_signal)();
        let PcbWiringResolution::Current { identity, plan } = &resolution else {
            return;
        };
        let current = firmware_position_projection::project(
            &snapshot.document,
            &live.identity,
            &live.ui_scope,
            PlanLifecycle::Current(identity, plan),
        );
        if !admits_edit(
            &request.identity,
            &request.key_id,
            FirmwarePositionAdmission {
                runtime_scope: Some(&live.ui_scope),
                accepted: &snapshot,
                current_plan: Some(identity),
                current_projection: &current,
            },
        ) {
            return;
        }
        let target = FirmwarePositionFeedbackTarget {
            ui_scope: request.identity.ui_scope.clone(),
            key_id: request.key_id.clone(),
        };
        let result = runtime.commit("firmware-position", firmware_resolver(request));
        firmware_feedback.set(result.err().map(|message| FirmwarePositionFeedback {
            target,
            state: FirmwarePositionFeedbackState::Failed(message),
        }));
    });

    let source = &props.source;
    let document = &source.document;
    let Some(board) = document
        .boards
        .iter()
        .find(|board| board.id == source.identity.scope.board_id)
    else {
        return rsx! {
            section { class: "{WIRING_SECTION_CLS}", role: "status",
                h2 { "Electrical wiring" }
                p { "The selected board wiring is unavailable." }
            }
        };
    };
    let active_part = (!props.board_overview)
        .then_some(source.active_part_id.as_deref())
        .flatten()
        .and_then(|part_id| {
            document
                .parts
                .iter()
                .find(|part| part.id == part_id && board.part_ids.contains(&part.id))
        });
    let active_kind = active_part.and_then(|part| definition(document, &part.definition_id));
    let board_section = |props: &PcbWiringInspectorProps| {
        rsx! { BoardWiring {
            inspector: props.clone(),
            on_resolve: wiring.on_resolve,
            board_failure: board_failure.clone(),
            remap_feedback,
            firmware_controls: firmware_panel(props, store, firmware_feedback, on_firmware_edit),
        } }
    };
    match (active_part, active_kind) {
        // A selected part the board no longer holds renders nothing.
        (Some(_), None) => rsx! {},
        (Some(part), Some(definition)) => match &definition.kind {
            PartKind::Controller => board_section(&props),
            PartKind::Switch => {
                let _ = (part, definition);
                part_input_settings::switch_section(&props.source, props.on_edit_board_wiring)
            }
            _ => rsx! {
                part_input_settings::PartSection {
                    source: props.source.clone(),
                    editable: mode::pcb_source(&store.runtime()).is_some(),
                }
            },
        },
        _ => board_section(&props),
    }
}

fn firmware_panel(
    props: &PcbWiringInspectorProps,
    store: AppStore,
    firmware_feedback: Signal<Option<FirmwarePositionFeedback>>,
    on_firmware_edit: EventHandler<FirmwarePositionEditRequest>,
) -> Element {
    let projection = firmware_position_projection(&props.source, &props.resolution);
    let feedback = firmware_feedback().filter(|feedback| {
        feedback
            .target
            .is_visible(&props.source.ui_scope, &projection)
    });
    let editable = guard_current(store, &store.runtime())
        && projection.identity.is_some()
        && !projection.keys.is_empty();
    rsx! {
        crate::firmware_positions::FirmwareKeymapPanel {
            projection, feedback, editable, on_change: on_firmware_edit,
        }
    }
}

fn definition<'a>(document: &'a ProjectDoc, definition_id: &str) -> Option<&'a PartDefinition> {
    document
        .definitions
        .iter()
        .find(|definition| definition.id == definition_id)
}

#[component]
fn BoardWiring(
    inspector: PcbWiringInspectorProps,
    on_resolve: Callback<()>,
    board_failure: boardstudio_web_ui_shared::scoped_commit::ScopedCommit,
    mut remap_feedback: Signal<Option<(String, Result<(), String>)>>,
    firmware_controls: Element,
) -> Element {
    let props = &inspector;
    let store = use_app_store();
    let mut net_filter = use_signal(|| "all");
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
    let Some(board) = document.boards.iter().find(|board| board.id == board_id) else {
        return rsx! {};
    };
    let configuration = document.hardware.as_ref().and_then(|hardware| {
        hardware
            .boards
            .iter()
            .find(|configuration| configuration.board_id == board.id)
    });
    let controller_choices: Vec<(String, String)> = board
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
                )
            })
        })
        .collect();
    let plan = matching_plan.as_deref();
    let notice = wiring_resolution_notice(&props.resolution, &props.source.identity);
    let pending = matches!(notice, WiringResolutionNotice::Pending);
    let mode = mode::board_mode(document, &board_id);
    let chosen_controller_id = configuration
        .and_then(|item| item.controller_part_id.as_deref())
        .or_else(|| plan.and_then(|plan| plan.controller_part_id.as_deref()))
        .filter(|id| controller_choices.iter().any(|(choice, _)| choice == *id));
    let controller_name = chosen_controller_id.map_or("No controller selected", |id| {
        controller_choices
            .iter()
            .find(|(choice, _)| choice == id)
            .map_or(id, |(_, label)| label.as_str())
    });
    let used_pins = plan.map(used_pins).unwrap_or_default();
    let free_pins = plan.map(|plan| plan.free_pins.as_slice()).unwrap_or(&[]);
    let pin_rows = plan
        .map(|plan| pins::assignments(&props.source, plan))
        .unwrap_or_default();
    let assignment_groups = pins::group_assignments(&pin_rows);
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
    let board_nets: Vec<_> = document
        .nets
        .iter()
        .filter(|net| part_connections::net_on_board(net, board))
        .collect();
    let total_nets = board_nets.len();
    let active_net_filter = net_filter();
    let filtered_nets: Vec<_> = board_nets
        .iter()
        .copied()
        .filter(|net| match active_net_filter {
            "row" => {
                let upper = net.name.to_ascii_uppercase();
                upper.starts_with("ROW") || upper.contains("_ROW")
            }
            "col" => {
                let upper = net.name.to_ascii_uppercase();
                upper.starts_with("COL") || upper.contains("_COL")
            }
            "other" => {
                let upper = net.name.to_ascii_uppercase();
                !upper.starts_with("ROW")
                    && !upper.contains("_ROW")
                    && !upper.starts_with("COL")
                    && !upper.contains("_COL")
            }
            _ => true,
        })
        .collect();
    rsx! {
        section { class: "{WIRING_SECTION_CLS} gap-3", aria_label: "Electrical wiring",
            div { class: "flex flex-col gap-2",
                div { class: "od-section-title",
                    span { "Placement & wiring" }
                    span { class: "od-badge", "{mode::mode_text(mode)}" }
                }
                SelectField::<ElectricalMode> {
                    label: "Wiring mode", value: mode, disabled: matching_plan.is_none(),
                    on_commit: {
                        let commit = commit.clone();
                        let board_id = board_id.clone();
                        move |mode| commit("pcb-wiring-mode", mode::mode_resolver(board_id.clone(), mode))
                    },
                    options: vec![(ElectricalMode::Matrix, "Matrix".into()), (ElectricalMode::Direct, "Direct GPIO".into())],
                }
                div { class: "flex flex-col",
                    div { class: "od-kv",
                        span { "Controller" }
                        span { title: "{controller_name}", "{controller_name}" }
                    }
                    if plan.is_some() && chosen_controller_id.is_some() {
                        div { class: "od-kv",
                            span { "Pin usage" }
                            span { "{used_pins.len()} used · {free_pins.len()} free" }
                        }
                    }
                    div { class: "od-kv",
                        span { "Nets" }
                        span { "{total_nets} on board" }
                    }
                }
                if controller_choices.is_empty() {
                    p { class: "!my-0", "Place a controller from Parts to assign this board’s wiring." }
                    Button { variant: ButtonVariant::Secondary, class: TOUCH_CLS, onclick: move |_| on_choose_controller.call(()), "Add controller" }
                }
                div { class: "flex flex-wrap gap-1.5 pt-0.5",
                    Button { variant: ButtonVariant::Secondary, class: "flex-1 {TOUCH_CLS}", disabled: pending || controller_choices.is_empty(),
                        onclick: move |_| on_resolve.call(()),
                        if pending { "Resolving…" } else { "Resolve automatically" }
                    }
                    Button { class: "flex-1 {TOUCH_CLS}", disabled: !apply_enabled,
                        onclick: {
                            let commit = commit.clone();
                            let board_id = board_id.clone();
                            let plan = matching_plan.clone();
                            move |_| if let Some(plan) = &plan {
                                commit("pcb-wiring-apply", mode::apply_resolver(board_id.clone(), (**plan).clone(), None));
                            }
                        }, "Apply wiring" }
                }
            }
            if let Some(message) = &board_failure_message {
                Alert { variant: AlertVariant::Destructive, "{message}" }
            }
            if handoff.is_some() || remap.is_some() {
                section { class: "grid gap-1.5 p-2.5 border border-border rounded-lg [&>strong]:text-xs [&>strong]:text-muted-foreground [&_p]:!m-0", aria_label: "Protected handoff",
                    strong { "Protected handoff" }
                    if let Some(handoff) = &handoff {
                        p { "Pins protected by PCB handoff at revision {handoff.revision}" }
                        InspectorSection { default_open: false, title: "Review PCB remap",
                            p { "Changing a protected assignment creates a new hardware revision. The old PCB and firmware must be regenerated before export." }
                            Button { variant: ButtonVariant::Secondary, class: TOUCH_CLS,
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
                            Ok(()) => rsx! { p { role: "status", "New PCB revision started. Regenerate PCB and firmware before export." } },
                            Err(message) => rsx! { Alert { variant: AlertVariant::Destructive, "{message}" } },
                        }
                    }
                }
            }
            match &notice {
                WiringResolutionNotice::Pending => rsx! { p { role: "status", Spinner {} "Resolving wiring…" } },
                WiringResolutionNotice::Failed(error) => rsx! { Alert { variant: AlertVariant::Destructive, "{error}" } },
                WiringResolutionNotice::Waiting if plan.is_none() => rsx! { p { role: "status", "Waiting for a current wiring plan." } },
                WiringResolutionNotice::Waiting => rsx! {},
            }
            if let Some(plan) = plan.filter(|plan| !plan.diagnostics.is_empty()) {
                div { class: "flex flex-col gap-1.5 border-t border-border pt-3",
                    div { class: "od-section-title",
                        span { "Review before handoff" }
                        span { class: "od-badge is-warn", "{plan.diagnostics.len()}" }
                    }
                    for (index, diagnostic) in plan.diagnostics.iter().enumerate() {
                        div {
                            key: "{index}",
                            class: if diagnostic.severity == "error" { "od-finding-row is-error" } else { "od-finding-row" },
                            svg {
                                view_box: "0 0 24 24",
                                fill: "none",
                                stroke: "currentColor",
                                stroke_width: "1.7",
                                stroke_linecap: "round",
                                stroke_linejoin: "round",
                                "aria-hidden": "true",
                                path { d: "M10.29 3.86 1.82 18a2 2 0 0 0 1.71 3h16.94a2 2 0 0 0 1.71-3L13.71 3.86a2 2 0 0 0-3.42 0Z" }
                                path { d: "M12 9v4" }
                                path { d: "M12 17h.01" }
                            }
                            div { class: "min-w-0",
                                strong { "{diagnostic.severity}" }
                                p { "{diagnostic.message}" }
                            }
                        }
                    }
                }
            }
            if let Some(review) = &existing_connections {
                div { class: "grid gap-1.5 p-2.5 border border-border rounded-lg [&>strong]:text-xs [&>strong]:text-muted-foreground [&_p]:!m-0",
                    strong { "Review existing connections" }
                    p { "{review.pin_count} pin connections already belong to {existing_names}. Switching them to automatic wiring removes these assignments so the board plan can replace them. Other connections stay in place. You can undo this change." }
                    Button { variant: ButtonVariant::Secondary, class: TOUCH_CLS, disabled: matching_plan.is_none(),
                        onclick: {
                            let commit = commit.clone();
                            let board_id = board_id.clone();
                            let plan = matching_plan.clone();
                            let review = review.clone();
                            move |_| if let Some(plan) = &plan {
                                commit("pcb-wiring-apply", mode::apply_resolver(board_id.clone(), (**plan).clone(), Some(review.clone())));
                            }
                        },
                        "Use automatic wiring for these connections"
                    }
                }
            }
            if let Some(plan) = plan {
                div { class: "border-t border-border pt-2",
                    InspectorSection { default_open: true, title: format!("Pin locks & assignments ({})", pin_rows.len()),
                        if chosen_controller_id.is_some() {
                            div { class: "grid gap-1.5 rounded-lg border border-border bg-muted/60 p-2.5 text-[11px] [&>div]:grid [&>div]:gap-0.5 [&_strong]:text-[10px] [&_strong]:font-semibold [&_strong]:uppercase [&_strong]:tracking-[0.06em] [&_strong]:text-muted-foreground [&_span]:text-foreground [&_span]:[overflow-wrap:anywhere]",
                                div { strong { "Used pins" } span { if used_pins.is_empty() { "None assigned" } else { "{used_pins.join(\" · \")}" } } }
                                div { strong { "Free pins" } span { if free_pins.is_empty() { "None available" } else { "{free_pins.join(\" · \")}" } } }
                            }
                        }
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
                            p { class: "text-muted-foreground", "Resolve the board to see controller, matrix, and peripheral assignments." }
                        }
                    }
                }
            }
            div { class: "border-t border-border pt-2",
                InspectorSection { default_open: false, title: format!("Nets ({total_nets})"),
                    div { class: "od-choice-row", role: "group", aria_label: "Filter nets",
                        for (id, label) in [
                            ("all", format!("All {total_nets}")),
                            ("row", "Rows".to_owned()),
                            ("col", "Cols".to_owned()),
                            ("other", "Other".to_owned()),
                        ] {
                            button {
                                key: "{id}",
                                r#type: "button",
                                aria_pressed: active_net_filter == id,
                                onclick: move |_| net_filter.set(id),
                                "{label}"
                            }
                        }
                    }
                    ul { class: "m-0 grid list-none gap-0.5 p-0",
                        for net in filtered_nets {
                            li { key: "{net.id}", class: "od-net-row",
                                strong { title: "{net.name}", "{net.name}" }
                                span { "{net.pins.len()} pins" }
                            }
                        }
                    }
                }
            }
            {firmware_controls}
        }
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

fn firmware_resolver(request: FirmwarePositionEditRequest) -> EditResolver {
    EditResolver::new("firmware-position", move |accepted: &AcceptedSnapshot| {
        let scope = &request.identity.ui_scope;
        let plan = mode::resolve_preview_plan(&accepted.document, &scope.board_id);
        let identity = WiringPlanIdentity {
            token: accepted.token,
            revision: accepted.document.revision,
            ..request.identity.plan.clone()
        };
        let projection = firmware_position_projection::project(
            &accepted.document,
            &identity,
            scope,
            PlanLifecycle::Current(&identity, &plan),
        );
        if !projection.keys.iter().any(|key| key.id == request.key_id) {
            return Resolution::Retire(
                "The firmware key was deleted or is no longer eligible on this board.".into(),
            );
        }
        if projection
            .bindings
            .get(&request.key_id)
            .map(String::as_str)
            .unwrap_or("&none")
            == request.binding
        {
            return Resolution::Unchanged;
        }
        Resolution::submit(
            vec![scope.board_id.clone(), request.key_id.clone()],
            EditOperation::SetKeyBinding {
                board_id: scope.board_id.clone(),
                key_id: request.key_id.clone(),
                binding: request.binding.clone(),
            },
        )
    })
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
