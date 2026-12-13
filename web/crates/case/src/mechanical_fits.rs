//! Closure hardware, fastener specifications and critical fit dimensions.
use crate::mechanical_projection::{
    MechanicalFitPart, MountChoice, critical_fit_parts, hardware_mount_choices,
};
use crate::mechanical_rules::{
    CLOSURE_DIMENSION_FIELDS, CLOSURE_INSERT_PRESETS, COORDINATE, HARDWARE_QUANTITY, SIZE,
    closure_preset_id, parse_screw_lengths,
};
use crate::mechanical_settings::{
    AXIS_X, AXIS_Y, Fields, MechanicalSettingsPatch, Sender, number, with_axis,
};
use boardstudio_core_mechanical::mechanical::change::{
    CriticalFitChange, HardwareChange, MechanicalCriticalFitTextField, MechanicalHardwareTextField,
};
use boardstudio_model::model::{
    CaseClosureSpec, EnclosureArchitecture, InsertInstallation, InternalClosureHardware,
    MechanicalConfiguration, MountKind, ScrewDrive, ScrewHeadProfile, ScrewLengthDatum,
};
use boardstudio_web_ui_shared::inspector_fields::{SelectField, TextCommitField};
use boardstudio_web_ui_shared::inspector_primitives::{ItemCard, PanelAccordion, SubSection};
use boardstudio_web_ui_shared::ui::{
    alert::{Alert, AlertVariant},
    button::{Button, ButtonSize, ButtonVariant},
};
use dioxus::prelude::*;
use std::rc::Rc;

fn mount_label(choice: &MountChoice) -> String {
    let kind = if choice.kind == MountKind::Boss {
        "boss"
    } else {
        "hole"
    };
    format!(
        "{} · {kind} · {:.1}, {:.1} mm",
        choice.part_name, choice.x, choice.y
    )
}

fn hardware_commit<V: 'static>(
    send: Sender,
    architecture: &EnclosureArchitecture,
    mut edit: impl FnMut(&mut InternalClosureHardware, V) + 'static,
) -> impl FnMut(V) + 'static {
    send.arch_commit(architecture, move |arch, value| {
        if let EnclosureArchitecture::Gasket {
            closure: CaseClosureSpec::Screws { hardware, .. },
            ..
        } = arch
        {
            edit(hardware, value);
        }
    })
}

#[component]
pub(crate) fn ClosureHardwareSection(
    architecture: EnclosureArchitecture,
    hardware: InternalClosureHardware,
    editable: bool,
    send: Sender,
) -> Element {
    let mut lengths_error = use_signal(|| None::<String>);
    let preset = closure_preset_id(&hardware).unwrap_or("custom");
    let mut presets = vec![("custom".to_owned(), "Custom dimensions".to_owned())];
    presets.extend(
        CLOSURE_INSERT_PRESETS
            .iter()
            .map(|preset| (preset.id.to_owned(), preset.label.to_owned())),
    );
    let fixed = hardware
        .fixed_length
        .map_or_else(|| "auto".to_owned(), |length| length.to_string());
    let mut length_options = vec![(
        "auto".to_owned(),
        "Automatic from available lengths".to_owned(),
    )];
    length_options.extend(
        hardware
            .screw_lengths
            .iter()
            .map(|length| (length.to_string(), format!("{length} mm"))),
    );
    let known = hardware.screw_lengths.clone();
    rsx! {
        SubSection { title: format!("Closure hardware · {}", hardware.thread),
            Fields { editable,
                p { class: "text-muted-foreground text-sm", "Custom screw and insert dimensions. Review these against your hardware; the starting M2 dimensions are not a supplier specification." }
                SelectField::<String> { label: "Insert size", value: preset.to_owned(), options: presets,
                    on_commit: {
                        let mut commit = hardware_commit(send, &architecture, |h, id: String| {
                            if let Ok(next) = h.with_insert_preset(&id) {
                                *h = next;
                            }
                        });
                        move |id: String| {
                            if id != "custom" {
                                commit(id);
                            }
                        }
                    } }
                SelectField::<ScrewDrive> { label: "Screw drive", value: hardware.drive.clone(),
                    options: vec![(ScrewDrive::Hex, "Hex socket".into()), (ScrewDrive::Torx, "Torx".into())],
                    on_commit: hardware_commit(send, &architecture, |h, v| h.drive = v) }
                SelectField::<InsertInstallation> { label: "Insert installation", value: hardware.installation.clone(),
                    options: vec![(InsertInstallation::HeatSet, "Heat-set · printed top".into()), (InsertInstallation::Tapped, "Tapped · machined top".into())],
                    on_commit: hardware_commit(send, &architecture, |h, v| h.installation = v) }
                SelectField::<String> { label: "Screw length", value: fixed, options: length_options,
                    on_commit: {
                        let mut commit = hardware_commit(send, &architecture, |h, fixed: Option<f64>| {
                            h.fixed_length = fixed;
                        });
                        move |next: String| {
                            let fixed = next.parse::<f64>().ok();
                            if fixed.is_none() || fixed.is_some_and(|length| known.contains(&length)) {
                                commit(fixed);
                            }
                        }
                    } }
                TextCommitField { label: "Available screw lengths (mm)", value: hardware.screw_lengths.iter().map(ToString::to_string).collect::<Vec<_>>().join(", "),
                    on_commit: {
                        let mut commit = hardware_commit(send, &architecture, |h, lengths: Vec<f64>| {
                            h.fixed_length = h.fixed_length.filter(|fixed| lengths.contains(fixed));
                            h.screw_lengths = lengths;
                        });
                        move |text: String| match parse_screw_lengths(&text) {
                            Ok(lengths) => { lengths_error.set(None); commit(lengths); }
                            Err(message) => lengths_error.set(Some(message)),
                        }
                    } }
                if let Some(message) = lengths_error() { Alert { variant: AlertVariant::Destructive, "{message}" } }
                PanelAccordion { title: "Advanced closure dimensions · mm".to_owned(), default_open: false, lazy: true,
                    TextCommitField { label: "Thread designation", value: hardware.thread.clone(),
                        on_commit: hardware_commit(send, &architecture, |h, v: String| h.thread = v.trim().to_owned()) }
                    SelectField::<ScrewHeadProfile> { label: "Screw head profile", value: hardware.head_profile.clone(),
                        options: vec![(ScrewHeadProfile::Flat, "Flat bearing surface".into()), (ScrewHeadProfile::Countersunk, "Countersunk".into())],
                        on_commit: hardware_commit(send, &architecture, |h, v| h.head_profile = v) }
                    SelectField::<ScrewLengthDatum> { label: "Screw length measured from", value: hardware.length_datum.clone(),
                        options: vec![(ScrewLengthDatum::UnderHead, "Under the head".into()), (ScrewLengthDatum::Overall, "Top of head · overall".into()), (ScrewLengthDatum::Unresolved, "Unknown".into())],
                        on_commit: hardware_commit(send, &architecture, |h, v| h.length_datum = v) }
                    for (label, range, slot) in CLOSURE_DIMENSION_FIELDS {
                        {number(label, "mm", range, *slot(&mut hardware.clone()), hardware_commit(send, &architecture, move |h, value| *slot(h) = value))}
                    }
                    p { class: "text-muted-foreground text-sm", "Thread changes do not resize the insert. Countersunk lengths include the head." }
                }
            }
        }
    }
}

#[component]
pub(crate) fn HardwareAndFitsSection(
    configuration: Rc<MechanicalConfiguration>,
    fit_parts: Rc<[MechanicalFitPart]>,
    fit_parts_resolved: bool,
    hardware_mounts: Rc<[MountChoice]>,
    editable: bool,
    send: Sender,
) -> Element {
    let parts = critical_fit_parts(&configuration, &fit_parts, fit_parts_resolved);
    let choices = hardware_mount_choices(&configuration, &hardware_mounts);
    let hardware = configuration.hardware.clone().unwrap_or_default();
    let fits = configuration.critical_fits.clone().unwrap_or_default();
    let (fit_count, hardware_count) = (fits.len(), hardware.len());
    rsx! {
        SubSection { title: "Hardware & critical fits".to_owned(), badge: format!("{hardware_count} hardware · {fit_count} fits"),
            Fields { editable,
                h3 { "Hardware" }
                if choices.is_empty() { p { class: "text-muted-foreground text-sm", "Add a suspension or closure mount to link a fastener specification to its generated feature." } }
                Button { variant: ButtonVariant::Secondary, disabled: choices.is_empty(),
                    onclick: { let first = choices.first().cloned(); move |_| if let Some(choice) = first.as_ref() { send.send(MechanicalSettingsPatch::Hardware(HardwareChange::Add { part_id: choice.part_id.clone(), feature_id: choice.feature_id.clone() })) } }, "Add hardware" }
                for item in hardware {
                    ItemCard {
                        key: "{item.id}",
                        title: if item.designation.is_empty() { "Hardware item".to_owned() } else { item.designation.clone() },
                        SelectField::<usize> { label: "Mount link", aria_label: "Mount link for hardware {item.id}", placeholder: "Choose generated mount…",
                            value: choices.iter().position(|choice| choice.part_id == item.part_id && choice.feature_id == item.feature_id).unwrap_or(usize::MAX),
                            options: choices.iter().enumerate().map(|(index, choice)| (index, mount_label(choice))).collect::<Vec<_>>(),
                            on_commit: { let (id, choices) = (item.id.clone(), choices.clone()); move |index: usize| if let Some(choice) = choices.get(index) {
                                send.send(MechanicalSettingsPatch::Hardware(HardwareChange::SetMount { hardware_id: id.clone(), part_id: choice.part_id.clone(), feature_id: choice.feature_id.clone() }))
                            } } }
                        for (label, field, value, allow_empty) in [
                            ("Designation", MechanicalHardwareTextField::Designation, item.designation.clone(), false),
                            ("Thread", MechanicalHardwareTextField::Thread, item.thread.clone(), false),
                            ("Tolerance", MechanicalHardwareTextField::Tolerance, item.tolerance.clone().unwrap_or_default(), true),
                            ("Notes", MechanicalHardwareTextField::Notes, item.notes.clone().unwrap_or_default(), true),
                        ] {
                            TextCommitField { key: "{label}", label, value, allow_empty, on_commit: { let id = item.id.clone(); move |value| send.send(MechanicalSettingsPatch::Hardware(HardwareChange::SetText { hardware_id: id.clone(), field, value })) } }
                        }
                        {number("Length", "mm", SIZE, item.length, { let id = item.id.clone(); move |value| send.send(MechanicalSettingsPatch::Hardware(HardwareChange::SetLength { hardware_id: id.clone(), value })) })}
                        {number("Quantity", "pcs", HARDWARE_QUANTITY, f64::from(item.quantity), { let id = item.id.clone(); move |value: f64| send.send(MechanicalSettingsPatch::Hardware(HardwareChange::SetQuantity { hardware_id: id.clone(), value: value.round() as u32 })) })}
                        Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm, aria_label: "Remove hardware {item.id}",
                            onclick: { let id = item.id.clone(); move |_| send.send(MechanicalSettingsPatch::Hardware(HardwareChange::Remove { hardware_id: id.clone() })) }, "Remove" }
                    }
                }
                h3 { "Critical fits" }
                p { class: "text-muted-foreground text-sm", "Endpoints are document XY coordinates. Length is calculated from the saved endpoints." }
                Button { variant: ButtonVariant::Secondary,
                    onclick: { let part_id = parts.first().map_or_else(|| "plate".to_owned(), |part| part.id.clone()); move |_| send.send(MechanicalSettingsPatch::CriticalFit(CriticalFitChange::Add { part_id: part_id.clone() })) }, "Add fit dimension" }
                for fit in fits {
                    ItemCard {
                        key: "{fit.id}",
                        title: if fit.label.is_empty() { "Fit dimension".to_owned() } else { fit.label.clone() },
                        SelectField::<String> { label: "Generated part", aria_label: "Part for critical fit {fit.id}", value: fit.part_id.clone(),
                            options: parts.iter().map(|part| (part.id.clone(), part.name.clone())).collect::<Vec<_>>(),
                            on_commit: { let id = fit.id.clone(); move |part_id| send.send(MechanicalSettingsPatch::CriticalFit(CriticalFitChange::SetPart { fit_id: id.clone(), part_id })) } }
                        for (label, field, value, allow_empty) in [
                            ("Dimension name", MechanicalCriticalFitTextField::Label, fit.label.clone(), false),
                            ("Tolerance", MechanicalCriticalFitTextField::Tolerance, fit.tolerance.clone(), true),
                        ] {
                            TextCommitField { key: "{label}", label, value, allow_empty, on_commit: { let id = fit.id.clone(); move |value| send.send(MechanicalSettingsPatch::CriticalFit(match field {
                                MechanicalCriticalFitTextField::Label => CriticalFitChange::SetLabel { fit_id: id.clone(), value },
                                MechanicalCriticalFitTextField::Tolerance => CriticalFitChange::SetTolerance { fit_id: id.clone(), value },
                            })) } }
                        }
                        for (label, point, is_from, axis) in [
                            ("From X", fit.from, true, AXIS_X), ("From Y", fit.from, true, AXIS_Y),
                            ("To X", fit.to, false, AXIS_X), ("To Y", fit.to, false, AXIS_Y),
                        ] {
                            {number(label, "mm", COORDINATE, *axis(&mut point.clone()), { let id = fit.id.clone(); move |value| {
                                let at = with_axis(point, axis, value);
                                let fit_id = id.clone();
                                send.send(MechanicalSettingsPatch::CriticalFit(if is_from { CriticalFitChange::SetFrom { fit_id, at } } else { CriticalFitChange::SetTo { fit_id, at } }))
                            } })}
                        }
                        output { class: "text-muted-foreground text-[0.6875rem] font-mono", "Measured {(fit.to.x - fit.from.x).hypot(fit.to.y - fit.from.y):.2} mm · {fit.tolerance}" }
                        Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm, aria_label: "Remove fit {fit.id}",
                            onclick: { let id = fit.id.clone(); move |_| send.send(MechanicalSettingsPatch::CriticalFit(CriticalFitChange::Remove { fit_id: id.clone() })) }, "Remove" }
                    }
                }
            }
        }
    }
}
