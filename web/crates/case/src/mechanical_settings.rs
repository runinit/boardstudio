//! Case mechanical inspector: declarative field sections over the accepted configuration.
//!
//! `use_mechanical_settings` projects the accepted snapshot into [`MechanicalSettingsState`] and
//! commits each request synchronously through `Runtime::commit`; [`MechanicalSettings`] reads that
//! state from Dioxus context (alongside [`CaseSelection`]) and renders the sections directly.
//! The 3D viewer reads the same state for its handles.
use crate::mechanical_fits::{ClosureHardwareSection, HardwareAndFitsSection};
use crate::mechanical_layers::{
    ContextualLayerInspector, GasketSupportInspector, ResolvedStack, StackupPreview,
    resolved_stack_rows,
};
use crate::mechanical_profiles::ManufacturingSection;
pub use crate::mechanical_profiles::MechanicalProfileExtractionPort;
pub use crate::mechanical_projection::*;
pub use crate::mechanical_rules::MechanicalSettingsPatchExt;
use crate::mechanical_rules::{FieldRange, dimension_range};
use crate::parts;
use crate::placement_types::{BatteryPlacementSummary, PlacementDiffSummary, PlacementHalf};
use crate::shared_viewer::CaseSelection;
use boardstudio_application::{
    AcceptedSnapshot, Durability, EditResolver, Lifecycle, Resolution, Scope, SnapshotToken,
};
use boardstudio_core_kernel::case::readers::body_mount_drills;
#[cfg(test)]
use boardstudio_core_mechanical::mechanical::change::MechanicalTarget;
use boardstudio_core_mechanical::mechanical::change::{BatteryChange, MechanicalEdit};
pub use boardstudio_core_mechanical::mechanical::change::{
    MechanicalChange as MechanicalSettingsPatch, MechanicalDimension, MountCollection,
};
use boardstudio_core_mechanical::mechanical::edit::{default_configuration, requires_projection};
use boardstudio_core_mechanical::mechanical::{
    DEFAULT_BOTTOM_FOAM_THICKNESS, MechanicalEditDisposition, default_plate_foam_thickness,
    evaluate_edit,
};
use boardstudio_model::model::{
    ClosureMount, DfmQuickFix, EditOperation, Finding, GasketPlacement, HardwareTransport,
    MechanicalAssembly, MechanicalConfiguration, MechanicalGasketAnchor, MechanicalGasketSupport,
    Mount, MountKind, PartDefinition, PlateMethod, Severity,
};
use boardstudio_web_runtime::captured_case::captured_case_inputs_cached;
#[cfg(target_arch = "wasm32")]
use boardstudio_web_runtime::captured_case::try_resolved_mechanical_cached;
use boardstudio_web_ui_model::{ScopedOwner, Workspace, use_app_store};
use boardstudio_web_ui_shared::inspector_fields::{NumericField, SelectField, ToggleField};
use boardstudio_web_ui_shared::inspector_primitives::{
    ChoiceRow, ChoiceStyle, FindingCard, ItemCard, PanelAccordion, PanelSection, SectionHeading,
    SubSection,
};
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
mod battery_section;
mod exterior_profile;
pub(crate) use exterior_profile::format_cap_summary_mm;
mod gasket;
mod part_mounting;
mod sandwich_top;
mod shell_joint;
mod tray;
mod visual_cards;

mod controls;
pub(crate) mod sections;
mod state;

pub(crate) use sections::DiagnosticsSection;

use state::{MechanicalEditStatus, MechanicalState, Source};
pub use state::{
    MechanicalGasketSupportRow, MechanicalSettingsEdit, MechanicalSettingsFeedback,
    MechanicalSettingsFeedbackState, MechanicalSettingsRequest, MechanicalSettingsState,
    use_mechanical_settings,
};
pub(crate) use state::{MechanicalSceneData, MechanicalSettingsSlot};

pub(crate) use controls::{
    AXIS_X, AXIS_Y, Fields, SavePcbMountingHoles, Sender, attachment_port_options, dimension,
    finding_list, gasket_anchor, gasket_lower_layer, gasket_support_id, is_gasket_layer,
    method_options, next_indexed_id, number, number_precision, parametric_slider, with_axis,
};
use controls::{
    SettingsBanner, bottom_foam_toggle_patch, mount_label, plate_foam_toggle_patch,
    submit_settings_request,
};
use sections::{
    CaseBuildSummary, ConstructionSection, DimensionsSection, OpeningsHardwareSection,
    ProcessManufacturingSection, ResetToDefaultsAction,
};

#[cfg(test)]
use controls::gasket_group;
#[cfg(all(test, not(target_arch = "wasm32")))]
use sections::ManufacturingFindings;
#[cfg(all(test, not(target_arch = "wasm32")))]
use state::SETTINGS_RESOLVES;
#[cfg(all(test, not(target_arch = "wasm32")))]
use state::plan_patch;

#[component]
pub(crate) fn MechanicalDiagnosticsPopup(on_show_finding: EventHandler<String>) -> Element {
    let state = try_use_context::<MechanicalSettingsSlot>().map(|slot| slot.current());
    let Some(state) = state else {
        return rsx! {};
    };
    let (Some(status), Some(source), Some(scene)) = (
        state.status.clone(),
        state.source.clone(),
        state.scene.clone(),
    ) else {
        return rsx! {};
    };
    let editable = status.editable;
    let identity = use_memo(use_reactive((&status.identity,), |(identity,)| identity));
    let send = Sender {
        identity: identity.into(),
        sequence: status.request_sequence,
        on_request: status.on_request,
    };
    let unsaved_pcb_holes = scene.assembly.as_ref().is_some_and(|assembly| {
        assembly
            .case
            .bodies
            .iter()
            .flat_map(|body| body_mount_drills(&body.body))
            .any(|drill| drill.id.starts_with(MechanicalAssembly::UNSAVED_PCB_HOLES))
    });
    rsx! {
        DiagnosticsSection {
            findings: scene.findings,
            quick_fixes: scene.quick_fixes,
            unsaved_pcb_holes,
            hole_loaded: source.hole_loaded,
            editable,
            send,
            on_show_finding,
        }
    }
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
fn MechanicalSettingsBody(
    state: MechanicalSettingsState,
    status: MechanicalEditStatus,
    source: Source,
    scene: MechanicalSceneData,
    basics_only: bool,
    on_show_finding: Option<EventHandler<String>>,
) -> Element {
    let _span = boardstudio_web_runtime::perf::PerfSpan::new("bs:case_settings_body");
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
        let disabled = status.disabled_reason.clone().filter(|_| !status.editable);
        return rsx! {
            section { class: "grid min-w-0 gap-4 border-0 bg-transparent p-0", aria_label: "Basic case setup",
                SettingsBanner {
                    disabled,
                    feedback: state.feedback,
                    hole_error: state.hole_error,
                    retry_hole: state.retry_hole,
                    hole_loaded: source.hole_loaded,
                    editable: status.editable,
                    send,
                }
                architecture::ConstructionEditor {
                    config: config.clone(),
                    send,
                    compact: true,
                    hydrated: true,
                    editable: status.editable,
                }
                ToggleField {
                    label: "Include a battery",
                    aria_label: "Include a battery",
                    checked: config.battery.is_some(),
                    disabled_reason: wireless_battery.or_else(|| reason.clone()),
                    on_commit: move |v| send.send(MechanicalSettingsPatch::Battery(BatteryChange::SetEnabled(v))),
                }
                div { class: "case-option-group",
                    div { class: "case-option-intro",
                        span { "Case process" }
                        small { "Default fabrication process" }
                    }
                    ChoiceRow::<PlateMethod> {
                        aria_label: "Case fabrication process".to_owned(),
                        value: config.method.clone(),
                        options: method_options(),
                        wrap: true,
                        disabled: !status.editable,
                        choice_style: ChoiceStyle::Mode,
                        on_select: move |v| send.send(MechanicalSettingsPatch::SetMethod(v)),
                    }
                }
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
            PanelSection { title: "Construction".to_owned(), aria_label: "Mechanical stack settings",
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
                if source.mechanical_state == MechanicalState::Authored {
                    ResetToDefaultsAction { editable, send }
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

    // While hardware placement mode is active, keep the Hardware Placement review panel
    // mounted even when a 3D gasket or layer handle is selected.
    let placement_active = try_use_context::<crate::case_viewport::PlacementDraftController>()
        .is_some_and(|controller| controller.is_active());
    // A selected layer or gasket support narrows the inspector to its own measurements.
    if !placement_active
        && let Some(layer) = scene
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
    if !placement_active
        && let Some(id) = gasket_support_id(&selected_layer)
        && let Some(support) = scene
            .gasket_supports
            .iter()
            .find(|support| support.id == id)
    {
        return rsx! {
            GasketSupportInspector {
                support: support.clone(),
                pcb_tab: config.architecture.uses_pcb_gasket_tabs(),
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

    let mut hydrated = use_signal(|| !cfg!(target_arch = "wasm32"));
    use_effect(move || {
        if *hydrated.peek() {
            return;
        }
        spawn(async move {
            boardstudio_web_runtime::platform::yield_for_paint().await;
            hydrated.set(true);
        });
    });
    // Always defer below-the-fold secondary inspector sections until after the
    // first paint even when idle prefetch already pre-settled mechanical
    // resolution, keeping the cold Case click frame under 50 ms.
    let show_secondary = hydrated();
    let unsaved_pcb_holes = scene.findings.iter().any(|finding| {
        finding
            .id
            .starts_with(MechanicalAssembly::UNSAVED_PCB_HOLES)
    });
    let closure_init_available = !unsaved_pcb_holes
        && config.effective_closure_mounts().is_none()
        && !config.architecture.is_gasket()
        && !scene.suggested_mounts.is_empty();
    let _ = (on_show_finding, unsaved_pcb_holes);
    let stack_count = resolved_stack_rows(&scene.layers).len();
    let stack_height = stack_height(&scene.layers);
    let enclosure_height = scene
        .assembly
        .as_deref()
        .and_then(|assembly| assembly.enclosure_height_mm);
    let case_height = enclosure_height.or(stack_height);
    let stack_summary = stack_height.map(|height| {
        if enclosure_height.is_some_and(|enclosure| (height - enclosure).abs() > 0.05) {
            format!("Stack thickness {height:.1} mm")
        } else {
            format!("Total {height:.1} mm")
        }
    });
    rsx! {
        div { class: "flex flex-col min-w-0 [&_h3]:m-0 [&_p]:m-0", aria_label: "Mechanical stack settings",
            HardwarePlacementDockPanel {}
            CaseBuildSummary { config: config.clone(), case_height }
            ConstructionSection {
                config: config.clone(),
                source: source.clone(),
                banner,
                show_secondary,
                editable,
                send,
            }
            if show_secondary {
                ProcessManufacturingSection {
                    owner: status.identity,
                    config: config.clone(),
                    assembly: scene.assembly,
                    editable,
                    send,
                }
                exterior_profile::ExteriorProfileSection {
                    profile: config.exterior_profile.clone(),
                    resolved_height_mm: enclosure_height,
                    editable,
                    send,
                }
                DimensionsSection { config: config.clone(), editable, send }
                PanelAccordion {
                    title: "Resolved stack height".to_owned(),
                    summary: stack_summary,
                    badge: format!("{stack_count} layers"),
                    default_open: false,
                    ResolvedStack { layers: scene.layers.clone(), selected: selected_layer, on_select_layer: state.on_select_layer }
                }
                OpeningsHardwareSection {
                    config: config.clone(),
                    auto_ports: source.auto_ports.clone(),
                    mechanical_state: source.mechanical_state,
                    hole_loaded: source.hole_loaded,
                    closure_init_available,
                    suggested: scene.suggested_mounts,
                    suggested_suspension_mounts: scene.suggested_suspension_mounts,
                    gasket_supports: scene.gasket_supports,
                    fit_parts: scene.fit_parts,
                    fit_parts_resolved: scene.fit_parts_resolved,
                    hardware_mounts: scene.hardware_mounts,
                    part_mounting: source.part_mounting.clone(),
                    on_select_layer: state.on_select_layer,
                    wireless_battery,
                    editable,
                    send,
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
            }
        }
    }
}

/// Overall height of the current (non-retained) stack rows, bottom to top.
fn stack_height(layers: &[MechanicalLayerRow]) -> Option<f64> {
    let (low, high) = layers
        .iter()
        .filter(|layer| !layer.is_previous && layer.thickness > 0.0)
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), layer| {
            (low.min(layer.z), high.max(layer.z + layer.thickness))
        });
    (high > low).then_some(high - low)
}

pub(crate) use sections::hardware_placement::{SUGGEST_ID, testid};

pub(crate) type PlacementView = Memo<Option<sections::hardware_placement::HardwarePlacementView>>;

// The floating toolbar and inspector share one diff and blocker projection.
// Only those leaves subscribe to the result during a drag.
pub(crate) fn use_placement_view_provider(
    placement: crate::case_viewport::PlacementDraftController,
) {
    let view = use_memo(move || placement_view(placement));
    use_context_provider(|| view);
}

fn placement_view(
    placement: crate::case_viewport::PlacementDraftController,
) -> Option<sections::hardware_placement::HardwarePlacementView> {
    placement.with_session(|session| {
        let half = PlacementHalf::from_label(&session.half_label);
        let blockers = sections::hardware_placement::placement_blocker_rows(
            &session.draft,
            &session.evaluations,
            |_| half,
        );
        let selected = session.selected_id.as_deref().and_then(|id| {
            session.draft.get(id).map(|candidate| {
                sections::hardware_placement::PlacementSelection {
                    item_id: id.to_owned(),
                    at: candidate.item.at(),
                    pinned: candidate.pinned,
                    rail: sections::hardware_placement::PlacementRailSelection::for_item(
                        &candidate.item,
                        placement.rail_length_bounds(id),
                        placement.rail_length_error(id),
                    ),
                    gasket: sections::hardware_placement::PlacementGasketSelection::for_item(
                        &candidate.item,
                        session.config.architecture.uses_pcb_gasket_tabs(),
                        placement.gasket_length_error(id),
                    ),
                }
            })
        });
        let diff = PlacementDiffSummary::between(&session.base_draft, &session.draft);
        let stale = session.stale.clone();
        let battery_summary = BatteryPlacementSummary::project(
            &session.draft,
            &session.evaluations,
            session.evaluator.accepted_enclosure_height_mm(),
            &session.part_references,
            &session.config.architecture,
            stale.as_ref(),
        );
        let battery_proposal = session.battery_proposal.clone();
        let battery_height_map = placement.height_map_legend_view();
        let battery_section = stale
            .is_none()
            .then(|| session.battery_section.clone())
            .flatten();
        let battery_section_open = stale.is_none() && session.battery_section_open;
        sections::hardware_placement::HardwarePlacementView {
            blockers: Rc::from(blockers),
            selected,
            battery_summary,
            battery_proposal,
            battery_height_map,
            battery_section,
            battery_section_open,
            diff,
            stale,
            error: placement.error(),
            block_reason: session.commit_block_reason(),
        }
    })
}

#[component]
fn HardwarePlacementDockPanel() -> Element {
    let placement = try_use_context::<crate::case_viewport::PlacementDraftController>();
    let case_selection = try_use_context::<CaseSelection>();
    let live_scope = try_use_context::<MechanicalSettingsSlot>()
        .and_then(|slot| slot.current().status)
        .map(|status| status.identity.scope);
    let review = try_use_context::<PlacementView>();
    let (Some(placement), Some(review)) = (placement, review) else {
        return rsx! {};
    };
    let Some(view) = review() else {
        return rsx! {};
    };
    rsx! {
        sections::hardware_placement::HardwarePlacementPanel {
            view,
            on_select: move |id: String| {
                placement.select_item(Some(id.clone()));
                if let (Some(selection), Some(scope)) = (case_selection, live_scope.as_ref())
                    && placement.candidate(&id).is_some_and(|candidate| {
                        matches!(
                            candidate.item,
                            boardstudio_core_mechanical::mechanical::live_interference::placement_draft::PlacementItem::GasketSupport { .. }
                        )
                    })
                {
                    selection.select_layer(scope.clone(), gasket_lower_layer(&id));
                }
            },
            on_set_position: move |(id, point): (String, boardstudio_model::model::Vec2)| {
                let _ = placement.set_item_position(&id, point);
            },
            on_nudge: move |nudge: sections::hardware_placement::PlacementNudge| {
                let (dx, dy) = match nudge.direction {
                    sections::hardware_placement::PlacementNudgeDirection::Left => (-nudge.step_mm, 0.0),
                    sections::hardware_placement::PlacementNudgeDirection::Right => (nudge.step_mm, 0.0),
                    sections::hardware_placement::PlacementNudgeDirection::Up => (0.0, nudge.step_mm),
                    sections::hardware_placement::PlacementNudgeDirection::Down => (0.0, -nudge.step_mm),
                };
                let _ = placement.nudge_selected(dx, dy);
            },
            on_toggle_pin: move |id: String| {
                let _ = placement.toggle_pin(&id);
            },
            on_set_rail_length: move |(id, length): (String, f64)| {
                let _ = placement.set_rail_length(&id, length);
            },
            on_fill_rail_run: move |id: String| {
                let _ = placement.fill_rail_run(&id);
            },
            on_remove_rail: move |id: String| {
                let _ = placement.remove_rail(&id);
            },
            on_set_gasket_length: move |(id, length): (String, f64)| {
                let _ = placement.set_gasket_support_length(&id, length);
            },
            on_unlink_gasket: move |id: String| {
                let _ = placement.unlink_gasket_support(&id);
            },
            on_accept_battery_proposal: move |()| {
                let _ = placement.accept_battery_proposal();
            },
            on_dismiss_battery_proposal: move |()| {
                placement.dismiss_battery_proposal();
            },
            on_toggle_battery_section: move |open: bool| {
                placement.set_battery_section_open(open);
            },
        }
    }
}

pub(super) fn dock_suggest(
    placement: crate::case_viewport::PlacementDraftController,
    runtime: &Runtime,
    scope: Option<&Scope>,
) {
    let Some(accepted) = runtime.with_model(|model| model.accepted.clone()) else {
        placement.set_error("No accepted project snapshot is open.");
        return;
    };
    let Some(scope) = scope else {
        placement.set_error(
            "The active board or workspace scope is unavailable; reopen placement to suggest locations.",
        );
        return;
    };
    if !placement.is_active_for(scope) {
        placement.set_error(
            "The active board or workspace scope changed; reopen placement to suggest locations.",
        );
        return;
    }
    let _ = placement.regenerate_unpinned(&accepted, scope);
}

pub(super) fn dock_apply(
    placement: crate::case_viewport::PlacementDraftController,
    runtime: &Rc<Runtime>,
    scope: Option<&Scope>,
    transient: Option<Signal<crate::shared_viewer::TransientView>>,
    bridge: Option<&crate::shared_viewer::Viewport3dControlBridge>,
    edit_mode: Option<Signal<Option<usize>>>,
) {
    let Some(scope) = scope else {
        placement.set_error(
            "The active board or workspace scope is unavailable; reopen placement before applying.",
        );
        return;
    };
    if !placement.is_active_for(scope) {
        placement.set_error(
            "The active board or workspace scope changed; reopen placement before applying.",
        );
        return;
    }
    let _ = placement.apply(runtime, transient, bridge, edit_mode);
}

#[cfg(test)]
mod tests;
