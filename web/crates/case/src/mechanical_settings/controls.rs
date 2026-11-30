use super::*;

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
/// Sends one patch with a fresh request id; `Copy` so every field closure can own it.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Sender {
    pub(super) identity: ReadSignal<ScopedOwner>,
    pub(super) sequence: CopyValue<u64>,
    pub(super) on_request: EventHandler<MechanicalSettingsRequest>,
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

pub(super) fn submit_settings_request(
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

pub(super) fn mount_label(kind: &MountKind) -> &'static str {
    if *kind == MountKind::Boss {
        "Boss"
    } else {
        "Hole"
    }
}

pub(super) fn mount_options() -> Vec<(MechanicalMount, String)> {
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
pub(super) fn SettingsBanner(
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
