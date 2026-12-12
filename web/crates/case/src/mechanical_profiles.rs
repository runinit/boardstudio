//! Manufacturing overrides and profile extraction port.
use crate::mechanical_projection::{
    MechanicalProcessTarget, MechanicalStabilizerFit, process_material_options,
};
use crate::mechanical_settings::{Fields, MechanicalSettingsPatch, Sender, method_options};
use boardstudio_core_mechanical::mechanical::change::ProcessChange;
use boardstudio_core_mechanical::mechanical::rules::{
    JLC_DFM_VERSION as JLC_CONSTRAINT_VERSION, LEGACY_DFM_VERSION as CONSTRAINT_VERSION,
};
use boardstudio_model::model::{
    ManufacturingProcessProfile, MechanicalExtraction, MechanicalPurposeMapping,
    MechanicalStabilizerKind,
};
use boardstudio_web_ui_shared::inspector_fields::{NumericField, SelectField};
use boardstudio_web_ui_shared::ui::{
    alert::{Alert, AlertVariant},
    button::{Button, ButtonSize, ButtonVariant},
};
use dioxus::prelude::*;
use std::{future::Future, pin::Pin, rc::Rc};

pub type ExtractionFuture = Pin<Box<dyn Future<Output = Result<MechanicalExtraction, String>>>>;

/// Reads a KiCad part's geometry for the given purpose mappings; the first argument is the definition id.
#[derive(Clone)]
pub struct MechanicalProfileExtractionPort(
    pub Rc<dyn Fn(String, Vec<MechanicalPurposeMapping>) -> ExtractionFuture>,
);

impl PartialEq for MechanicalProfileExtractionPort {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

fn constraint_version(version: &str) -> &str {
    if version.is_empty() {
        CONSTRAINT_VERSION
    } else {
        version
    }
}

fn preset_options() -> Vec<(Option<ManufacturingProcessProfile>, String)> {
    use ManufacturingProcessProfile as Profile;
    Profile::ALL
        .into_iter()
        .map(|profile| {
            let label = match profile {
                Profile::Jlc3dpFdm => "JLC3DP · FDM",
                Profile::Jlc3dpSla => "JLC3DP · SLA",
                Profile::Jlc3dpMjfSls => "JLC3DP · MJF / SLS",
                Profile::JlcCncMetal => "JLCCNC · Metal",
                Profile::JlcCncPlastic => "JLCCNC · Plastic",
                Profile::JlcPcbFr4 => "JLCPCB · FR-4",
            };
            (Some(profile), label.to_owned())
        })
        .collect()
}

#[component]
pub(crate) fn ManufacturingSection(
    targets: Rc<[MechanicalProcessTarget]>,
    stabilizers: Rc<[MechanicalStabilizerFit]>,
    editable: bool,
    send: Sender,
) -> Element {
    rsx! {
        Fields { editable,
            h4 { "Per-part process overrides" }
            for target in targets.iter() {
                article { key: "{target.part_id}", class: "grid gap-1.5",
                    strong { "{target.name}" }
                    if target.preset_configurable {
                        SelectField::<Option<ManufacturingProcessProfile>> {
                            label: "JLCPCB Manufacturing Preset",
                            aria_label: "JLCPCB Manufacturing Preset for {target.name}",
                            value: target.process.as_ref().and_then(|process| process.profile),
                            placeholder: "Choose a preset",
                            options: preset_options(),
                            on_commit: { let part_id = target.part_id.clone(); move |profile| {
                                if let Some(profile) = profile {
                                    send.send(MechanicalSettingsPatch::Process(ProcessChange::SetPreset { part_id: part_id.clone(), profile }));
                                }
                            } },
                        }
                    }
                    if let Some(process) = target.process.clone() {
                        if target.role.is_soft_element() {
                            output { "Cut sheet" }
                        } else {
                            SelectField::<boardstudio_model::model::PlateMethod> { label: "Method", value: process.method.clone(), options: method_options(),
                                on_commit: { let id = target.part_id.clone(); move |method| send.send(MechanicalSettingsPatch::Process(ProcessChange::SetMethod { part_id: id.clone(), method })) } }
                        }
                        SelectField::<String> { label: "Material", value: process.material.clone(),
                            options: process_material_options(&process),
                            on_commit: { let id = target.part_id.clone(); move |material| send.send(MechanicalSettingsPatch::Process(ProcessChange::SetMaterial { part_id: id.clone(), material })) } }
                        if target.thickness_configurable {
                            NumericField { label: "Finished thickness", unit: "mm", step: 0.1,
                                value: process.thickness.unwrap_or(target.default_thickness),
                                // Core allows a zero-thickness process override only for soft elements.
                                min: if target.role.is_soft_element() { 0.0 } else { 0.1 },
                                max: boardstudio_model::model::MAX_COORDINATE_MM,
                                on_commit: { let id = target.part_id.clone(); move |thickness| send.send(MechanicalSettingsPatch::Process(ProcessChange::SetThickness { part_id: id.clone(), thickness })) } }
                        }
                        p { class: "text-muted-foreground text-sm", "Constraint set " code { "{constraint_version(&process.constraints_version)}" } }
                        if !matches!(process.constraints_version.as_str(), "" | CONSTRAINT_VERSION | JLC_CONSTRAINT_VERSION) {
                            Alert { variant: AlertVariant::Destructive, "Unsupported constraint set. Diagnostics will block export." }
                        }
                        Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm, aria_label: "Remove process override for {target.name}",
                            onclick: { let id = target.part_id.clone(); move |_| send.send(MechanicalSettingsPatch::Process(ProcessChange::RemoveOverride { part_id: id.clone() })) }, "Remove" }
                    } else {
                        Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm, aria_label: "Add process override for {target.name}",
                            onclick: { let id = target.part_id.clone(); move |_| send.send(MechanicalSettingsPatch::Process(ProcessChange::AddOverride { part_id: id.clone() })) }, "Add process override" }
                    }
                }
            }
            h4 { "Stabilizer fit · {stabilizers.len()} wide keys" }
            for stabilizer in stabilizers.iter() {
                article { key: "{stabilizer.part_id}", class: "grid gap-1.5",
                    strong { "{stabilizer.reference} · {stabilizer.key_units}u" }
                    SelectField::<MechanicalStabilizerKind> { label: "Stabilizer", aria_label: "Stabilizer for {stabilizer.reference}", value: stabilizer.current.kind.clone(),
                        options: {
                            let mut options = vec![(MechanicalStabilizerKind::PcbMount, format!("Cherry PCB mount · {}u", stabilizer.default.units)), (MechanicalStabilizerKind::None, "None".into())];
                            if stabilizer.current.profile.is_some() { options.push((MechanicalStabilizerKind::PlateMount, "Custom plate mount".into())); }
                            options
                        },
                        on_commit: { let current = stabilizer.current.clone(); move |kind| { let mut next = current.clone(); next.kind = kind; send.send(MechanicalSettingsPatch::SetStabilizerKind(next)) } } }
                    p { class: "text-muted-foreground text-sm", "Size and orientation follow the key layout." }
                }
            }
            if stabilizers.is_empty() { p { class: "text-muted-foreground text-sm", "No keys in this layout need stabilizers." } }
        }
    }
}
