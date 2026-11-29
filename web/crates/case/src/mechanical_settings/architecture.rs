//! Enclosure architecture picker: kind selector plus the nested gasket,
//! two-piece, and sandwich editors. Every control commits a whole-struct
//! [`MechanicalSettingsPatch::SetArchitecture`] patch; the pure helpers below
//! keep current nested specs when the kind is unchanged and supply valid
//! defaults when it changes.
use super::gasket::{GasketSection, default_compression};
use super::tray::TraySection;
use super::{MechanicalSettingsPatch, Sender};
use boardstudio_model::model::{
    AlignmentLipSpec, BlockerSpec, CaseClosureSpec, EnclosureArchitecture, GasketCarrier,
    GasketStyle, MechanicalBottomStyle, PlateMode, StackLayerKind, StackLayerSpec, TrayProfile,
    TwoPieceSpec,
};
use boardstudio_web_ui_shared::inspector_fields::{NumericField, SelectField, ToggleField};
use boardstudio_web_ui_shared::ui::button::{Button, ButtonSize, ButtonVariant};
use dioxus::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArchitectureKind {
    Auto,
    Tray,
    Rigid,
    Gasket,
    TopMount,
    BottomMount,
    IntegratedPlate,
    Sandwich,
    TwoPiece,
}

fn architecture_options() -> Vec<(ArchitectureKind, String)> {
    use ArchitectureKind::*;
    vec![
        (Auto, "Auto (follow mount style)".into()),
        (Tray, "Tray".into()),
        (Rigid, "Rigid".into()),
        (Gasket, "Gasket".into()),
        (TopMount, "Top mount".into()),
        (BottomMount, "Bottom mount".into()),
        (IntegratedPlate, "Integrated plate".into()),
        (Sandwich, "Sandwich".into()),
        (TwoPiece, "Two-piece".into()),
    ]
}

pub(crate) fn architecture_kind(architecture: Option<&EnclosureArchitecture>) -> ArchitectureKind {
    match architecture {
        None => ArchitectureKind::Auto,
        Some(EnclosureArchitecture::Tray) => ArchitectureKind::Tray,
        Some(EnclosureArchitecture::Rigid { .. }) => ArchitectureKind::Rigid,
        Some(EnclosureArchitecture::Gasket { .. }) => ArchitectureKind::Gasket,
        Some(EnclosureArchitecture::TopMount { .. }) => ArchitectureKind::TopMount,
        Some(EnclosureArchitecture::BottomMount { .. }) => ArchitectureKind::BottomMount,
        Some(EnclosureArchitecture::IntegratedPlate { .. }) => ArchitectureKind::IntegratedPlate,
        Some(EnclosureArchitecture::Sandwich { .. }) => ArchitectureKind::Sandwich,
        Some(EnclosureArchitecture::TwoPiece { .. }) => ArchitectureKind::TwoPiece,
    }
}

pub(crate) fn default_two_piece() -> TwoPieceSpec {
    TwoPieceSpec {
        bezel_top_height: 8.0,
        bezel_margin: 2.0,
        parting_seam_z: None,
        lip: None,
        blocker: None,
    }
}

/// Framed 4-layer sandwich stack: 3.0 mm solid base (clears the PCB), an 8.1 mm
/// auto-solved open mid frame, the 1.5 mm switch plate, and a 3.0 mm open upper
/// bezel. Shared by the kind default and the curated Sandwich preset.
pub(crate) fn default_sandwich_layers() -> Vec<StackLayerSpec> {
    vec![
        StackLayerSpec {
            id: "bottom".into(),
            name: "Bottom plate".into(),
            kind: StackLayerKind::ClosedPlate,
            thickness: 3.0,
            inset: None,
        },
        StackLayerSpec {
            id: "mid".into(),
            name: "Mid frame".into(),
            kind: StackLayerKind::OpenMidFrame,
            thickness: 8.1,
            inset: None,
        },
        StackLayerSpec {
            id: "plate".into(),
            name: "Switch plate".into(),
            kind: StackLayerKind::SwitchPlate,
            thickness: 1.5,
            inset: None,
        },
        StackLayerSpec {
            id: "bezel".into(),
            name: "Upper bezel".into(),
            kind: StackLayerKind::OpenMidFrame,
            thickness: 3.0,
            inset: None,
        },
    ]
}

pub(crate) fn default_stack_layer(id: String) -> StackLayerSpec {
    StackLayerSpec {
        name: id.clone(),
        id,
        kind: StackLayerKind::ClosedPlate,
        thickness: 8.0,
        inset: None,
    }
}

pub(crate) fn default_architecture(kind: ArchitectureKind) -> Option<EnclosureArchitecture> {
    use ArchitectureKind::*;
    match kind {
        Auto => None,
        Tray => Some(EnclosureArchitecture::Tray),
        Rigid => Some(EnclosureArchitecture::Rigid {
            integrated_plate_frame: false,
            bottom_style: Some(MechanicalBottomStyle::Shell),
            middle_frame: false,
        }),
        Gasket => Some(EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Plate,
            plate_mode: PlateMode::Plated,
            compression: None,
            closure: None,
            two_piece: None,
        }),
        TopMount => Some(EnclosureArchitecture::TopMount {
            two_piece: default_two_piece(),
        }),
        BottomMount => Some(EnclosureArchitecture::BottomMount {
            two_piece: default_two_piece(),
        }),
        IntegratedPlate => Some(EnclosureArchitecture::IntegratedPlate {
            two_piece: default_two_piece(),
        }),
        Sandwich => Some(EnclosureArchitecture::Sandwich {
            layers: default_sandwich_layers(),
        }),
        TwoPiece => Some(EnclosureArchitecture::TwoPiece {
            spec: default_two_piece(),
        }),
    }
}

/// Switch to `kind`, keeping the current nested specs when the kind matches
/// and supplying valid defaults otherwise.
pub(crate) fn switch_architecture_kind(
    current: Option<&EnclosureArchitecture>,
    kind: ArchitectureKind,
) -> Option<EnclosureArchitecture> {
    if architecture_kind(current) == kind {
        return current.cloned();
    }
    default_architecture(kind)
}

/// The nested two-piece spec for the four data-carrying two-piece variants.
pub(crate) fn two_piece_of(architecture: Option<&EnclosureArchitecture>) -> Option<TwoPieceSpec> {
    match architecture {
        Some(
            EnclosureArchitecture::TopMount { two_piece }
            | EnclosureArchitecture::BottomMount { two_piece }
            | EnclosureArchitecture::IntegratedPlate { two_piece },
        ) => Some(two_piece.clone()),
        Some(EnclosureArchitecture::TwoPiece { spec }) => Some(spec.clone()),
        _ => None,
    }
}

pub(crate) fn with_two_piece(
    architecture: &EnclosureArchitecture,
    spec: TwoPieceSpec,
) -> EnclosureArchitecture {
    match architecture {
        EnclosureArchitecture::TopMount { .. } => {
            EnclosureArchitecture::TopMount { two_piece: spec }
        }
        EnclosureArchitecture::BottomMount { .. } => {
            EnclosureArchitecture::BottomMount { two_piece: spec }
        }
        EnclosureArchitecture::IntegratedPlate { .. } => {
            EnclosureArchitecture::IntegratedPlate { two_piece: spec }
        }
        EnclosureArchitecture::TwoPiece { .. } => EnclosureArchitecture::TwoPiece { spec },
        other => other.clone(),
    }
}

pub(crate) fn with_stack_layers(
    architecture: &EnclosureArchitecture,
    layers: Vec<StackLayerSpec>,
) -> EnclosureArchitecture {
    match architecture {
        EnclosureArchitecture::Sandwich { .. } => EnclosureArchitecture::Sandwich { layers },
        other => other.clone(),
    }
}

pub(crate) fn default_lip() -> AlignmentLipSpec {
    AlignmentLipSpec {
        width: 1.5,
        height: 2.0,
        radial_clearance: 0.1,
        vertical_clearance: 0.1,
    }
}

pub(crate) fn default_blocker() -> BlockerSpec {
    BlockerSpec {
        gap_mm: 0.5,
        blocked_regions: Vec::new(),
    }
}

pub(crate) fn next_layer_id(layers: &[StackLayerSpec]) -> String {
    let mut index = layers.len() + 1;
    loop {
        let id = format!("layer-{index}");
        if layers.iter().all(|layer| layer.id != id) {
            return id;
        }
        index += 1;
    }
}

/// Move layer `index` one step (`up` toward the stack bottom), clamping at the
/// ends; out-of-range indices return the layers unchanged.
pub(crate) fn moved_layer(
    layers: &[StackLayerSpec],
    index: usize,
    up: bool,
) -> Vec<StackLayerSpec> {
    let mut next = layers.to_vec();
    if index >= next.len() {
        return next;
    }
    if up && index > 0 {
        next.swap(index, index - 1);
    } else if !up && index + 1 < next.len() {
        next.swap(index, index + 1);
    }
    next
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CasePreset {
    RecessedTray,
    TopMount,
    FloatingPcbGasket,
    PlateTabGasket,
    SandwichFramed,
}

pub(crate) fn preset_options() -> Vec<(CasePreset, String)> {
    vec![
        (CasePreset::RecessedTray, "Recessed Tray".into()),
        (CasePreset::TopMount, "Top Mount".into()),
        (CasePreset::FloatingPcbGasket, "Floating-PCB Gasket".into()),
        (CasePreset::PlateTabGasket, "Plate-Tab Gasket".into()),
        (CasePreset::SandwichFramed, "Sandwich (Framed)".into()),
    ]
}

/// Curated one-click architecture for `preset`. Unlike the kind selector (which
/// preserves nested specs on same-kind switches), a preset always resets to the
/// curated values: the Recessed Tray selects the Tray architecture over the
/// sticky Recessed / auto-rim tray settings, and both gasket presets carry the
/// 2.0 mm @ 15% Poron stack with outboard-screw closure.
pub(crate) fn preset_architecture(preset: CasePreset) -> EnclosureArchitecture {
    match preset {
        CasePreset::RecessedTray => EnclosureArchitecture::Tray,
        CasePreset::TopMount => {
            let mut two_piece = default_two_piece();
            two_piece.parting_seam_z = Some(3.0);
            EnclosureArchitecture::TopMount { two_piece }
        }
        CasePreset::FloatingPcbGasket => EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Pcb,
            plate_mode: PlateMode::Plated,
            compression: Some(default_compression()),
            closure: Some(CaseClosureSpec::Screws { hardware_id: None }),
            two_piece: None,
        },
        CasePreset::PlateTabGasket => EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Plate,
            plate_mode: PlateMode::Plated,
            compression: Some(default_compression()),
            closure: Some(CaseClosureSpec::Screws { hardware_id: None }),
            two_piece: None,
        },
        CasePreset::SandwichFramed => EnclosureArchitecture::Sandwich {
            layers: default_sandwich_layers(),
        },
    }
}

fn layer_kind_options() -> Vec<(StackLayerKind, String)> {
    vec![
        (StackLayerKind::ClosedPlate, "Closed plate".into()),
        (StackLayerKind::OpenMidFrame, "Open mid frame".into()),
        (StackLayerKind::SwitchPlate, "Switch plate".into()),
        (StackLayerKind::Diffuser, "Diffuser".into()),
    ]
}

fn commit_two_piece(
    send: Sender,
    architecture: Option<EnclosureArchitecture>,
    mutate: impl FnOnce(&mut TwoPieceSpec),
) {
    let Some(architecture) = architecture.as_ref() else {
        return;
    };
    let Some(mut spec) = two_piece_of(Some(architecture)) else {
        return;
    };
    mutate(&mut spec);
    send.send(MechanicalSettingsPatch::SetArchitecture(Some(
        with_two_piece(architecture, spec),
    )));
}

/// Architecture kind selector with the curated presets and the nested tray,
/// gasket, two-piece, and sandwich editors. Rendered inside the Construction
/// fields so the surrounding fieldset owns editability.
#[component]
pub(crate) fn ArchitectureSection(
    architecture: Option<EnclosureArchitecture>,
    tray_profile: Option<TrayProfile>,
    tray_rim_height: Option<f64>,
    send: Sender,
) -> Element {
    rsx! {
        div { class: "od-field-row", role: "group", "aria-label": "Quick presets",
            for (preset, label) in preset_options() {
                Button {
                    variant: ButtonVariant::Secondary,
                    size: ButtonSize::Sm,
                    aria_label: "Apply {label} preset",
                    onclick: move |_| {
                        send.send(MechanicalSettingsPatch::SetArchitecture(Some(
                            preset_architecture(preset),
                        )));
                    },
                    "{label}"
                }
            }
        }
        SelectField::<ArchitectureKind> {
            label: "Enclosure architecture",
            value: architecture_kind(architecture.as_ref()),
            options: architecture_options(),
            on_commit: {
                let architecture = architecture.clone();
                move |kind| {
                    send.send(MechanicalSettingsPatch::SetArchitecture(
                        switch_architecture_kind(architecture.as_ref(), kind),
                    ));
                }
            },
        }
        if architecture_kind(architecture.as_ref()) == ArchitectureKind::Tray {
            TraySection { tray_profile, tray_rim_height, send }
        }
        if let Some(arch) = architecture.clone() {
            if matches!(arch, EnclosureArchitecture::Gasket { .. }) {
                GasketSection { architecture: arch, send }
            }
        }
        if two_piece_of(architecture.as_ref()).is_some() {
            NumericField {
                label: "Bezel top height",
                unit: "mm",
                value: two_piece_of(architecture.as_ref()).map(|spec| spec.bezel_top_height).unwrap_or(0.0),
                min: 0.0,
                max: 25.0,
                step: 0.5,
                on_commit: {
                    let architecture = architecture.clone();
                    move |value| commit_two_piece(send, architecture.clone(), |spec| spec.bezel_top_height = value)
                },
            }
            NumericField {
                label: "Bezel margin",
                unit: "mm",
                value: two_piece_of(architecture.as_ref()).map(|spec| spec.bezel_margin).unwrap_or(0.0),
                min: 0.0,
                max: 10.0,
                step: 0.1,
                on_commit: {
                    let architecture = architecture.clone();
                    move |value| commit_two_piece(send, architecture.clone(), |spec| spec.bezel_margin = value)
                },
            }
            ToggleField {
                label: "Custom parting seam",
                checked: two_piece_of(architecture.as_ref()).and_then(|spec| spec.parting_seam_z).is_some(),
                on_commit: {
                    let architecture = architecture.clone();
                    move |enabled: bool| commit_two_piece(send, architecture.clone(), |spec| {
                        spec.parting_seam_z = enabled.then_some(3.5);
                    })
                },
            }
            if let Some(seam) = two_piece_of(architecture.as_ref()).and_then(|spec| spec.parting_seam_z) {
                NumericField {
                    label: "Parting seam Z",
                    unit: "mm",
                    value: seam,
                    min: -20.0,
                    max: 20.0,
                    step: 0.1,
                    on_commit: {
                        let architecture = architecture.clone();
                        move |value| commit_two_piece(send, architecture.clone(), |spec| {
                            spec.parting_seam_z = Some(value);
                        })
                    },
                }
            }
            ToggleField {
                label: "Alignment lip",
                checked: two_piece_of(architecture.as_ref()).and_then(|spec| spec.lip).is_some(),
                on_commit: {
                    let architecture = architecture.clone();
                    move |enabled: bool| commit_two_piece(send, architecture.clone(), |spec| {
                        spec.lip = enabled.then(default_lip);
                    })
                },
            }
            if let Some(lip) = two_piece_of(architecture.as_ref()).and_then(|spec| spec.lip) {
                NumericField {
                    label: "Lip width",
                    unit: "mm",
                    value: lip.width,
                    min: 0.2,
                    max: 10.0,
                    step: 0.1,
                    on_commit: {
                        let architecture = architecture.clone();
                        move |value| commit_two_piece(send, architecture.clone(), |spec| {
                            if let Some(lip) = spec.lip.as_mut() {
                                lip.width = value;
                            }
                        })
                    },
                }
                NumericField {
                    label: "Lip height",
                    unit: "mm",
                    value: lip.height,
                    min: 0.2,
                    max: 10.0,
                    step: 0.1,
                    on_commit: {
                        let architecture = architecture.clone();
                        move |value| commit_two_piece(send, architecture.clone(), |spec| {
                            if let Some(lip) = spec.lip.as_mut() {
                                lip.height = value;
                            }
                        })
                    },
                }
            }
            ToggleField {
                label: "Blocker",
                checked: two_piece_of(architecture.as_ref()).and_then(|spec| spec.blocker).is_some(),
                on_commit: {
                    let architecture = architecture.clone();
                    move |enabled: bool| commit_two_piece(send, architecture.clone(), |spec| {
                        spec.blocker = enabled.then(default_blocker);
                    })
                },
            }
            if let Some(blocker) = two_piece_of(architecture.as_ref()).and_then(|spec| spec.blocker) {
                NumericField {
                    label: "Blocker gap",
                    unit: "mm",
                    value: blocker.gap_mm,
                    min: 0.0,
                    max: 5.0,
                    step: 0.1,
                    on_commit: {
                        let architecture = architecture.clone();
                        move |value| commit_two_piece(send, architecture.clone(), |spec| {
                            if let Some(blocker) = spec.blocker.as_mut() {
                                blocker.gap_mm = value;
                            }
                        })
                    },
                }
            }
        }
        if let Some(arch) = architecture.clone() {
            if let EnclosureArchitecture::Sandwich { layers } = &arch {
                for (index, layer) in layers.iter().cloned().enumerate() {
                    fieldset { key: "{layer.id}", class: "grid gap-2 rounded-md border border-border p-2.5",
                        legend { "Layer {index + 1}" }
                        SelectField::<StackLayerKind> {
                            label: "Layer kind",
                            value: layer.kind,
                            options: layer_kind_options(),
                            on_commit: {
                                let (arch, layers, id) = (arch.clone(), layers.clone(), layer.id.clone());
                                move |kind| {
                                    let mut next = layers.clone();
                                    if let Some(entry) = next.iter_mut().find(|entry| entry.id == id) {
                                        entry.kind = kind;
                                    }
                                    send.send(MechanicalSettingsPatch::SetArchitecture(Some(
                                        with_stack_layers(&arch, next),
                                    )));
                                }
                            },
                        }
                        NumericField {
                            label: "Thickness",
                            unit: "mm",
                            value: layer.thickness,
                            min: 0.1,
                            max: 30.0,
                            step: 0.1,
                            on_commit: {
                                let (arch, layers, id) = (arch.clone(), layers.clone(), layer.id.clone());
                                move |value| {
                                    let mut next = layers.clone();
                                    if let Some(entry) = next.iter_mut().find(|entry| entry.id == id) {
                                        entry.thickness = value;
                                    }
                                    send.send(MechanicalSettingsPatch::SetArchitecture(Some(
                                        with_stack_layers(&arch, next),
                                    )));
                                }
                            },
                        }
                        div { class: "od-field-row",
                            if index > 0 {
                                Button {
                                    variant: ButtonVariant::Ghost,
                                    size: ButtonSize::Sm,
                                    aria_label: "Move layer {index + 1} up",
                                    onclick: {
                                        let (arch, layers) = (arch.clone(), layers.clone());
                                        move |_| {
                                            send.send(MechanicalSettingsPatch::SetArchitecture(Some(
                                                with_stack_layers(&arch, moved_layer(&layers, index, true)),
                                            )));
                                        }
                                    },
                                    "Up"
                                }
                            }
                            if index + 1 < layers.len() {
                                Button {
                                    variant: ButtonVariant::Ghost,
                                    size: ButtonSize::Sm,
                                    aria_label: "Move layer {index + 1} down",
                                    onclick: {
                                        let (arch, layers) = (arch.clone(), layers.clone());
                                        move |_| {
                                            send.send(MechanicalSettingsPatch::SetArchitecture(Some(
                                                with_stack_layers(&arch, moved_layer(&layers, index, false)),
                                            )));
                                        }
                                    },
                                    "Down"
                                }
                            }
                            Button {
                                variant: ButtonVariant::Ghost,
                                size: ButtonSize::Sm,
                                disabled: layers.len() <= 1,
                                aria_label: "Remove layer {index + 1}",
                                onclick: {
                                    let (arch, layers, id) = (arch.clone(), layers.clone(), layer.id.clone());
                                    move |_| {
                                        let next: Vec<_> = layers
                                        .iter()
                                        .filter(|entry| entry.id != id)
                                        .cloned()
                                        .collect();
                                        send.send(MechanicalSettingsPatch::SetArchitecture(Some(
                                            with_stack_layers(&arch, next),
                                        )));
                                    }
                                },
                                "Remove"
                            }
                        }
                    }
                }
                Button {
                    variant: ButtonVariant::Secondary,
                    onclick: {
                        let (arch, layers) = (arch.clone(), layers.clone());
                        move |_| {
                            let mut next = layers.clone();
                            next.push(default_stack_layer(next_layer_id(&next)));
                            send.send(MechanicalSettingsPatch::SetArchitecture(Some(
                                with_stack_layers(&arch, next),
                            )));
                        }
                    },
                    "Add layer"
                }
            }
        }
    }
}

#[cfg(test)]
mod sandwich_preset_tests {
    use super::*;

    #[test]
    fn default_sandwich_clears_pcb_and_has_upper_bezel() {
        let Some(EnclosureArchitecture::Sandwich { layers }) =
            default_architecture(ArchitectureKind::Sandwich)
        else {
            panic!("expected sandwich preset");
        };
        assert_eq!(layers.len(), 4);
        assert_eq!(layers[0].kind, StackLayerKind::ClosedPlate);
        assert_eq!(layers[1].kind, StackLayerKind::OpenMidFrame);
        assert_eq!(layers[2].kind, StackLayerKind::SwitchPlate);
        assert_eq!(layers[3].kind, StackLayerKind::OpenMidFrame);
        let floor = 3.5 - layers[1].thickness;
        assert!((floor - -4.6).abs() < 1e-9);
        assert!(floor < -1.6);
        assert_eq!(layers[0].thickness, 3.0);
        assert_eq!(layers[2].thickness, 1.5);
        assert_eq!(layers[3].thickness, 3.0);
    }
}
