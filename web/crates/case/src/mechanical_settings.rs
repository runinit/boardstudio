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
use crate::mechanical_pair::{
    MechanicalPairFeatureRow, MechanicalPairLinkOption, MechanicalPairProjectionPort, link_preview,
    pair_link_options_cached, pair_projection_cached, reviewed_fingerprint,
};
use crate::mechanical_profiles::ManufacturingSection;
pub use crate::mechanical_profiles::MechanicalProfileExtractionPort;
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
use boardstudio_web_ui_shared::inspector_fields::{NumericField, SelectField, ToggleField};
use boardstudio_web_ui_shared::inspector_primitives::{
    DisclosureCard, FindingCard, ItemCard, PanelAccordion, PanelSection, SectionHeading, SubSection,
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
mod exterior_profile;
mod gasket;
mod part_mounting;
mod tray;

mod controls;
mod sections;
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
    Fields, SavePcbMountingHoles, Sender, attachment_port_options, dimension, finding_list,
    gasket_anchor, gasket_support_id, is_gasket_layer, method_options,
};
use controls::{
    SettingsBanner, bottom_foam_toggle_patch, mount_label, mount_options, plate_foam_toggle_patch,
    submit_settings_request,
};
use sections::{ConstructionSection, DimensionsSection, OpeningsHardwareSection};

#[cfg(test)]
use controls::gasket_group;
#[cfg(test)]
use sections::ManufacturingFindings;
#[cfg(all(test, not(target_arch = "wasm32")))]
use state::SETTINGS_RESOLVES;
#[cfg(test)]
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
            .filter_map(|body| body.body.mounts.as_ref())
            .flatten()
            .any(|mount| mount.id.starts_with(MechanicalAssembly::UNSAVED_PCB_HOLES))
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
    let _ = (on_show_finding, unsaved_pcb_holes);
    let stack_count = resolved_stack_rows(&scene.layers).len();
    rsx! {
        div { class: "flex flex-col min-w-0 [&_h3]:m-0 [&_p]:m-0", aria_label: "Mechanical stack settings",
            ConstructionSection {
                config: config.clone(),
                source: source.clone(),
                show_secondary,
                banner,
                editable,
                send,
            }
            if show_secondary {
                DimensionsSection { config: config.clone(), editable, send }
                PanelAccordion {
                    title: "Resolved stack height".to_owned(),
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
                    on_select_layer: state.on_select_layer,
                    wireless_battery,
                    editable,
                    send,
                }
                exterior_profile::ExteriorProfileSection {
                    profile: config.exterior_profile.clone(),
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
                PanelAccordion {
                    title: "Linked halves".to_owned(),
                    default_open: false,
                    finding_key: "pair".to_owned(),
                    sections::LinkedHalvesBody { owner: status.identity.clone(), ready: state.resolution_settled, hole: state.hole, editable, send }
                }
                PanelAccordion {
                    title: "Manufacturing overrides".to_owned(),
                    default_open: false,
                    lazy: true,
                    sections::LazyManufacturingSection { owner: status.identity, config: config.clone(), assembly: scene.assembly, editable, send }
                }

                PanelAccordion {
                    title: "Configuration management".to_owned(),
                    default_open: false,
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
}

#[cfg(test)]
mod tests;
