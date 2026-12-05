//! Enclosure architecture picker: kind selector plus the nested gasket,
//! two-piece, and sandwich editors. Every control commits a whole-struct
//! [`MechanicalSettingsPatch::SetArchitecture`] patch; the pure helpers below
//! keep current nested specs when the kind is unchanged and supply valid
//! defaults when it changes.
use super::gasket::GasketSection;
use super::tray::TraySection;
use super::visual_cards::{CaseSectionDiagram, VisualChoice, VisualChoiceGrid};
use super::{MechanicalSettingsPatch, Sender};
use boardstudio_model::model::{
    AlignmentLipSpec, BlockerSpec, EnclosureArchitecture, GasketCarrier, GasketStyle,
    MechanicalBottomStyle, MechanicalConfiguration, MechanicalMount, PlateMode, StackLayerKind,
    StackLayerSpec, TrayProfile, TwoPieceSpec,
};
use boardstudio_web_ui_shared::inspector_fields::{NumericField, SelectField, ToggleField};
use boardstudio_web_ui_shared::inspector_primitives::{
    ChoiceRow, ItemCard, StatusBadge, StatusBadgeTone,
};
use boardstudio_web_ui_shared::ui::button::{Button, ButtonSize, ButtonVariant};
use dioxus::prelude::*;
use std::rc::Rc;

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

/// Effective architecture shown in the unified picker: resolves `None`
/// (legacy auto-follow) from `config.mount` so the user always sees a concrete
/// construction without a separate Mount Style dropdown.
pub(crate) fn effective_architecture_kind(config: &MechanicalConfiguration) -> ArchitectureKind {
    match architecture_kind(config.architecture.as_ref()) {
        ArchitectureKind::Auto => match config.mount {
            MechanicalMount::Tray => ArchitectureKind::Tray,
            MechanicalMount::Rigid => ArchitectureKind::Rigid,
            MechanicalMount::Gasket => ArchitectureKind::Gasket,
        },
        explicit => explicit,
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

const PRESET_CARDS: [(CasePreset, &str, &str, CaseSectionDiagram); 5] = [
    (
        CasePreset::RecessedTray,
        "Recessed Tray",
        "Tray · recessed",
        CaseSectionDiagram::RecessedPreset,
    ),
    (
        CasePreset::TopMount,
        "Top Mount",
        "Bezel · 8.0 mm",
        CaseSectionDiagram::TopPreset,
    ),
    (
        CasePreset::FloatingPcbGasket,
        "Floating-PCB Gasket",
        "PCB tabs · Poron",
        CaseSectionDiagram::FloatingPreset,
    ),
    (
        CasePreset::PlateTabGasket,
        "Plate-Tab Gasket",
        "Plate tabs · Poron",
        CaseSectionDiagram::TabbedPreset,
    ),
    (
        CasePreset::SandwichFramed,
        "Sandwich (Framed)",
        "4 layers · framed",
        CaseSectionDiagram::SandwichPreset,
    ),
];

/// Returns the matching preset when `config` exactly matches one of the 5
/// curated construction presets, or `None` for custom combinations.
pub(crate) fn active_preset(config: &MechanicalConfiguration) -> Option<CasePreset> {
    if effective_architecture_kind(config) == ArchitectureKind::Tray
        && config.tray_profile.unwrap_or_default() == TrayProfile::Recessed
        && config.tray_rim_height.is_none()
    {
        return Some(CasePreset::RecessedTray);
    }
    let arch = config.architecture.as_ref()?;
    [
        CasePreset::TopMount,
        CasePreset::FloatingPcbGasket,
        CasePreset::PlateTabGasket,
        CasePreset::SandwichFramed,
    ]
    .into_iter()
    .find(|preset| *arch == preset_architecture(*preset))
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
        CasePreset::FloatingPcbGasket => EnclosureArchitecture::floating_pcb_gasket_default(),
        CasePreset::PlateTabGasket => EnclosureArchitecture::plate_tab_gasket_default(),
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

fn two_piece_commit<V: 'static>(
    send: Sender,
    architecture: &Option<EnclosureArchitecture>,
    mut apply: impl FnMut(&mut TwoPieceSpec, V) + 'static,
) -> impl FnMut(V) + 'static {
    let architecture = architecture.clone();
    move |value| commit_two_piece(send, architecture.clone(), |spec| apply(spec, value))
}

fn commit_layers(send: Sender, arch: &EnclosureArchitecture, layers: Vec<StackLayerSpec>) {
    send.send(MechanicalSettingsPatch::SetArchitecture(Some(
        with_stack_layers(arch, layers),
    )));
}

fn layer_field_commit<V: 'static>(
    send: Sender,
    arch: &EnclosureArchitecture,
    layers: &[StackLayerSpec],
    id: &str,
    mut apply: impl FnMut(&mut StackLayerSpec, V) + 'static,
) -> impl FnMut(V) + 'static {
    let (arch, layers, id) = (arch.clone(), layers.to_vec(), id.to_owned());
    move |value| {
        let mut next = layers.clone();
        if let Some(entry) = next.iter_mut().find(|entry| entry.id == id) {
            apply(entry, value);
        }
        commit_layers(send, &arch, next);
    }
}

/// Visual 5-card construction preset strip with active-state detection and a
/// `Custom` status note when the current configuration diverges from all presets.
#[component]
pub(crate) fn PresetStrip(config: Rc<MechanicalConfiguration>, send: Sender) -> Element {
    let active = active_preset(&config);
    let options = PRESET_CARDS
        .into_iter()
        .map(|(preset, label, detail, diagram)| {
            VisualChoice::new(preset, label, detail, diagram)
                .with_aria_label(format!("Apply {label} preset"))
        })
        .collect();
    rsx! {
        div { class: "case-presets",
            VisualChoiceGrid::<CasePreset> {
                hint: "Applying a preset fills the architecture step below.",
                aria_label: "Construction presets",
                selected: active,
                options,
                on_select: move |preset| {
                    send.send(MechanicalSettingsPatch::SetArchitecture(Some(
                        preset_architecture(preset),
                    )));
                },
            }
            if active.is_none() {
                p { class: "case-custom-note", role: "status",
                    StatusBadge { label: "Custom".to_owned(), tone: StatusBadgeTone::Warn }
                    "Current combination does not match a preset."
                }
            }
        }
    }
}

const PRIMARY_ARCHITECTURES: [(ArchitectureKind, &str, &str, CaseSectionDiagram); 4] = [
    (
        ArchitectureKind::Tray,
        "Tray",
        "One-piece shell with standoffs",
        CaseSectionDiagram::Tray,
    ),
    (
        ArchitectureKind::TopMount,
        "Top mount",
        "Plate screwed to upper bezel",
        CaseSectionDiagram::Top,
    ),
    (
        ArchitectureKind::Gasket,
        "Gasket",
        "Suspended on resilient pads",
        CaseSectionDiagram::Gasket,
    ),
    (
        ArchitectureKind::Sandwich,
        "Sandwich",
        "Stacked perimeter layers",
        CaseSectionDiagram::Sandwich,
    ),
];

const MORE_ARCHITECTURES: [(ArchitectureKind, &str); 4] = [
    (ArchitectureKind::BottomMount, "Bottom mount"),
    (ArchitectureKind::IntegratedPlate, "Integrated plate"),
    (ArchitectureKind::Rigid, "Rigid"),
    (ArchitectureKind::TwoPiece, "Two-piece"),
];

fn rigid_fields(config: &MechanicalConfiguration) -> (MechanicalBottomStyle, bool, bool) {
    match config.architecture.as_ref() {
        Some(EnclosureArchitecture::Rigid {
            bottom_style,
            middle_frame,
            integrated_plate_frame,
        }) => (
            bottom_style
                .clone()
                .or_else(|| config.bottom_style.clone())
                .unwrap_or(MechanicalBottomStyle::Shell),
            *middle_frame,
            *integrated_plate_frame,
        ),
        _ => (
            config
                .bottom_style
                .clone()
                .unwrap_or(MechanicalBottomStyle::Shell),
            config.middle_frame.unwrap_or(false),
            config.integrated_plate_frame,
        ),
    }
}

fn commit_rigid(
    send: Sender,
    bottom_style: MechanicalBottomStyle,
    middle_frame: bool,
    integrated_plate_frame: bool,
) {
    send.send(MechanicalSettingsPatch::SetArchitecture(Some(
        EnclosureArchitecture::Rigid {
            integrated_plate_frame,
            bottom_style: Some(bottom_style),
            middle_frame,
        },
    )));
}

#[component]
fn RigidSection(config: Rc<MechanicalConfiguration>, send: Sender) -> Element {
    let (bottom_style, middle_frame, integrated_plate_frame) = rigid_fields(&config);
    let bottom_choices = vec![
        VisualChoice::new(
            MechanicalBottomStyle::Shell,
            "Tray shell",
            "Shell with raised walls",
            CaseSectionDiagram::BottomTray,
        ),
        VisualChoice::new(
            MechanicalBottomStyle::Sheet,
            "Flat sheet",
            "Flat bottom sheet",
            CaseSectionDiagram::FlatSheet,
        ),
    ];
    rsx! {
        VisualChoiceGrid::<MechanicalBottomStyle> {
            label: "Bottom construction",
            hint: "How a rigid case closes below",
            selected: Some(bottom_style.clone()),
            options: bottom_choices,
            on_select: move |next| commit_rigid(send, next, middle_frame, integrated_plate_frame),
        }
        if bottom_style == MechanicalBottomStyle::Sheet {
            ToggleField {
                label: "Add middle frame",
                checked: middle_frame,
                on_commit: {
                    let bottom_style = bottom_style.clone();
                    move |enabled| commit_rigid(send, bottom_style.clone(), enabled, integrated_plate_frame)
                },
            }
        }
        ToggleField {
            label: "Integrate plate frame into case",
            checked: integrated_plate_frame,
            on_commit: move |enabled| commit_rigid(send, bottom_style.clone(), middle_frame, enabled),
        }
    }
}

#[component]
fn TwoPieceSection(
    architecture: Option<EnclosureArchitecture>,
    two_piece: TwoPieceSpec,
    send: Sender,
) -> Element {
    rsx! {
        div { class: "od-field-row",
            NumericField {
                label: "Bezel top height",
                unit: "mm",
                value: two_piece.bezel_top_height,
                min: 0.0,
                max: 25.0,
                step: 0.5,
                on_commit: two_piece_commit(send, &architecture, |spec, v| spec.bezel_top_height = v),
            }
            NumericField {
                label: "Bezel margin",
                unit: "mm",
                value: two_piece.bezel_margin,
                min: 0.0,
                max: 10.0,
                step: 0.1,
                on_commit: two_piece_commit(send, &architecture, |spec, v| spec.bezel_margin = v),
            }
        }
        ToggleField {
            label: "Custom parting seam",
            checked: two_piece.parting_seam_z.is_some(),
            on_commit: two_piece_commit(send, &architecture, |spec, on: bool| {
                spec.parting_seam_z = on.then_some(3.0);
            }),
        }
        if let Some(seam) = two_piece.parting_seam_z {
            NumericField {
                label: "Parting seam Z",
                unit: "mm",
                value: seam,
                min: -20.0,
                max: 20.0,
                step: 0.1,
                on_commit: two_piece_commit(send, &architecture, |spec, v| spec.parting_seam_z = Some(v)),
            }
        }
        ToggleField {
            label: "Alignment lip",
            checked: two_piece.lip.is_some(),
            on_commit: two_piece_commit(send, &architecture, |spec, on: bool| {
                spec.lip = on.then(default_lip);
            }),
        }
        if let Some(lip) = two_piece.lip {
            div { class: "od-field-row",
                NumericField {
                    label: "Lip width",
                    unit: "mm",
                    value: lip.width,
                    min: 0.2,
                    max: 10.0,
                    step: 0.1,
                    on_commit: two_piece_commit(send, &architecture, |spec, v| {
                        if let Some(lip) = spec.lip.as_mut() {
                            lip.width = v;
                        }
                    }),
                }
                NumericField {
                    label: "Lip height",
                    unit: "mm",
                    value: lip.height,
                    min: 0.2,
                    max: 10.0,
                    step: 0.1,
                    on_commit: two_piece_commit(send, &architecture, |spec, v| {
                        if let Some(lip) = spec.lip.as_mut() {
                            lip.height = v;
                        }
                    }),
                }
            }
        }
        ToggleField {
            label: "Blocker",
            checked: two_piece.blocker.is_some(),
            on_commit: two_piece_commit(send, &architecture, |spec, on: bool| {
                spec.blocker = on.then(default_blocker);
            }),
        }
        if let Some(blocker) = two_piece.blocker {
            NumericField {
                label: "Blocker gap",
                unit: "mm",
                value: blocker.gap_mm,
                min: 0.0,
                max: 5.0,
                step: 0.1,
                on_commit: two_piece_commit(send, &architecture, |spec, v| {
                    if let Some(blocker) = spec.blocker.as_mut() {
                        blocker.gap_mm = v;
                    }
                }),
            }
        }
    }
}

#[component]
fn SandwichSection(arch: EnclosureArchitecture, send: Sender) -> Element {
    let EnclosureArchitecture::Sandwich { layers } = &arch else {
        return rsx! {};
    };
    rsx! {
        for (index, layer) in layers.iter().cloned().enumerate() {
            ItemCard { key: "{layer.id}", title: format!("Layer {}", index + 1),
                SelectField::<StackLayerKind> {
                    label: "Layer kind",
                    value: layer.kind,
                    options: layer_kind_options(),
                    on_commit: layer_field_commit(send, &arch, layers, &layer.id, |entry, kind| entry.kind = kind),
                }
                NumericField {
                    label: "Thickness",
                    unit: "mm",
                    value: layer.thickness,
                    min: 0.1,
                    max: 30.0,
                    step: 0.1,
                    on_commit: layer_field_commit(send, &arch, layers, &layer.id, |entry, value| entry.thickness = value),
                }
                div { class: "od-field-row",
                    if index > 0 {
                        Button {
                            variant: ButtonVariant::Ghost,
                            size: ButtonSize::Sm,
                            aria_label: "Move layer {index + 1} up",
                            onclick: {
                                let (arch, layers) = (arch.clone(), layers.clone());
                                move |_| commit_layers(send, &arch, moved_layer(&layers, index, true))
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
                                move |_| commit_layers(send, &arch, moved_layer(&layers, index, false))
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
                                let next = layers.iter().filter(|entry| entry.id != id).cloned().collect();
                                commit_layers(send, &arch, next);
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
                    commit_layers(send, &arch, next);
                }
            },
            "Add layer"
        }
    }
}

/// Unified enclosure architecture picker plus the conditional tray, gasket,
/// two-piece, sandwich, and rigid editors. Rendered inside `Architecture & mount`.
#[component]
pub(crate) fn ArchitectureSection(
    config: Rc<MechanicalConfiguration>,
    send: Sender,
    #[props(default = true)] hydrated: bool,
) -> Element {
    let active_kind = effective_architecture_kind(&config);
    let architecture = config.architecture.clone();
    let primary_choices = PRIMARY_ARCHITECTURES
        .into_iter()
        .map(|(kind, label, detail, diagram)| {
            VisualChoice::new(kind, label, detail, diagram).with_aria_label(label)
        })
        .collect();
    let more_choices = MORE_ARCHITECTURES
        .into_iter()
        .map(|(kind, label)| (kind, label.to_owned()))
        .collect();
    rsx! {
        VisualChoiceGrid::<ArchitectureKind> {
            label: "Enclosure architecture",
            hint: "How the case holds the plate and PCB",
            selected: Some(active_kind),
            options: primary_choices,
            on_select: {
                let architecture = architecture.clone();
                move |kind| {
                    send.send(MechanicalSettingsPatch::SetArchitecture(
                        switch_architecture_kind(architecture.as_ref(), kind),
                    ));
                }
            },
        }
        div { class: "case-option-group",
            div { class: "case-option-intro",
                span { "More architectures" }
                small { "Less common constructions" }
            }
            ChoiceRow::<ArchitectureKind> {
                aria_label: "More architectures".to_owned(),
                value: active_kind,
                options: more_choices,
                wrap: true,
                on_select: {
                    let architecture = architecture.clone();
                    move |kind| {
                        send.send(MechanicalSettingsPatch::SetArchitecture(
                            switch_architecture_kind(architecture.as_ref(), kind),
                        ));
                    }
                },
            }
        }
        if hydrated {
            match active_kind {
                ArchitectureKind::Tray => rsx! {
                    TraySection {
                        tray_profile: config.tray_profile,
                        tray_rim_height: config.tray_rim_height,
                        send,
                    }
                },
                ArchitectureKind::Gasket => {
                    let gasket_arch = match architecture.as_ref() {
                        Some(arch @ EnclosureArchitecture::Gasket { .. }) => arch.clone(),
                        _ => EnclosureArchitecture::Gasket {
                            style: GasketStyle::PoronStrip,
                            carrier: GasketCarrier::Plate,
                            plate_mode: PlateMode::Plated,
                            compression: None,
                            closure: None,
                            two_piece: None,
                        },
                    };
                    rsx! { GasketSection { architecture: gasket_arch, send } }
                }
                ArchitectureKind::Rigid => rsx! { RigidSection { config: config.clone(), send } },
                ArchitectureKind::TopMount
                | ArchitectureKind::BottomMount
                | ArchitectureKind::IntegratedPlate
                | ArchitectureKind::TwoPiece => {
                    if let Some(two_piece) = two_piece_of(architecture.as_ref()) {
                        rsx! { TwoPieceSection { architecture, two_piece, send } }
                    } else {
                        rsx! {}
                    }
                }
                ArchitectureKind::Sandwich => {
                    if let Some(arch) = architecture {
                        rsx! { SandwichSection { arch, send } }
                    } else {
                        rsx! {}
                    }
                }
                ArchitectureKind::Auto => rsx! {},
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
