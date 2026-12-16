//! Enclosure architecture picker: kind selector plus the nested gasket,
//! two-piece, and sandwich editors. Every control commits a whole-struct
//! [`MechanicalSettingsPatch::SetArchitecture`] patch; the pure helpers below
//! keep current nested specs when the kind is unchanged and supply valid
//! defaults when it changes.
use super::gasket::{GasketSection, with_carrier};
use super::shell_joint::ui::ExteriorJointSection;
use super::tray::{TraySection, tray_with_profile};
use super::visual_cards::{
    CaseSectionDiagram, VisualChoice, VisualChoicePicker, visual_choice_label,
};
use super::{
    MechanicalSettingsEdit, MechanicalSettingsPatch, Sender, next_indexed_id, number,
    parametric_slider, submit_settings_request,
};
use crate::parametric_preview::CaseParametricPreviewController;
use boardstudio_application::{AcceptedSnapshot, Scope};
use boardstudio_core_mechanical::mechanical::MechanicalEditDisposition;
use boardstudio_core_mechanical::mechanical::change::MechanicalEdit;
use boardstudio_core_mechanical::mechanical::edit::{
    GasketTabRegionSummary, MechanicalDependentChange, MechanicalEditPreview, preview_edits,
};
use boardstudio_model::model::{
    AlignmentLipSpec, BlockerSpec, CaseClosureSpec, EnclosureArchitecture, GasketCarrier,
    GasketCompressionSpec, GasketStyle, MechanicalBottomStyle, MechanicalConfiguration, PlateMode,
    StackLayerKind, StackLayerSpec, TrayProfile, TwoPieceSpec,
};
use boardstudio_web_runtime::MechanicalPreviewPatch;
use boardstudio_web_ui_model::try_use_app_store;
use boardstudio_web_ui_shared::inspector_fields::{NumericField, SelectField, ToggleField};
use boardstudio_web_ui_shared::inspector_primitives::{ItemCard, StatusBadge, StatusBadgeTone};
use boardstudio_web_ui_shared::ui::{
    button::{Button, ButtonSize, ButtonVariant},
    callout::{Callout, CalloutVariant},
};
use dioxus::prelude::*;
use std::rc::Rc;

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArchitectureKind {
    Tray,
    Rigid,
    Gasket,
    TopMount,
    BottomMount,
    IntegratedPlate,
    Sandwich,
    TwoPiece,
}

#[cfg(test)]
pub(crate) fn architecture_kind(architecture: &EnclosureArchitecture) -> ArchitectureKind {
    match architecture {
        EnclosureArchitecture::Tray { .. } => ArchitectureKind::Tray,
        EnclosureArchitecture::Rigid { .. } => ArchitectureKind::Rigid,
        EnclosureArchitecture::Gasket { .. } => ArchitectureKind::Gasket,
        EnclosureArchitecture::TopMount { .. } => ArchitectureKind::TopMount,
        EnclosureArchitecture::BottomMount { .. } => ArchitectureKind::BottomMount,
        EnclosureArchitecture::IntegratedPlate { .. } => ArchitectureKind::IntegratedPlate,
        EnclosureArchitecture::Sandwich { .. } => ArchitectureKind::Sandwich,
        EnclosureArchitecture::TwoPiece { .. } => ArchitectureKind::TwoPiece,
    }
}

pub(crate) fn default_two_piece() -> TwoPieceSpec {
    TwoPieceSpec {
        bezel_top_height: 8.0,
        bezel_margin: 2.0,
        bezel_overhang: 2.0,
        parting_seam_z: None,
        lip: None,
        blocker: None,
        overlap: None,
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

pub(crate) fn default_tray() -> EnclosureArchitecture {
    EnclosureArchitecture::Tray {
        profile: TrayProfile::default(),
        rim_height_mm: None,
    }
}

pub(crate) fn default_gasket() -> EnclosureArchitecture {
    EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Plate,
        plate_mode: PlateMode::Plated,
        compression: GasketCompressionSpec::poron_default(),
        closure: CaseClosureSpec::default_screws(),
        tuning: Default::default(),
        pad: Default::default(),
        two_piece: None,
    }
}

pub(crate) fn default_rigid() -> EnclosureArchitecture {
    EnclosureArchitecture::Rigid {
        integrated_plate_frame: false,
        bottom_style: MechanicalBottomStyle::Shell,
        middle_frame: false,
    }
}

pub(crate) fn default_sandwich() -> EnclosureArchitecture {
    EnclosureArchitecture::Sandwich {
        layers: default_sandwich_layers(),
    }
}

/// Test-only presets per kind; production paths use [`default_tray`],
/// [`default_gasket`] and the `with_*` axis helpers.
#[cfg(test)]
pub(crate) fn default_architecture(kind: ArchitectureKind) -> EnclosureArchitecture {
    use ArchitectureKind::*;
    match kind {
        Tray => default_tray(),
        Rigid => default_rigid(),
        Gasket => default_gasket(),
        TopMount => EnclosureArchitecture::TopMount {
            two_piece: default_two_piece(),
        },
        BottomMount => EnclosureArchitecture::BottomMount {
            two_piece: default_two_piece(),
        },
        IntegratedPlate => EnclosureArchitecture::IntegratedPlate {
            two_piece: default_two_piece(),
        },
        Sandwich => default_sandwich(),
        TwoPiece => EnclosureArchitecture::TwoPiece {
            spec: default_two_piece(),
        },
    }
}

/// Switch to `kind`, keeping the current nested specs when the kind matches
/// and supplying valid defaults otherwise.
#[cfg(test)]
pub(crate) fn switch_architecture_kind(
    current: &EnclosureArchitecture,
    kind: ArchitectureKind,
) -> EnclosureArchitecture {
    if architecture_kind(current) == kind {
        return current.clone();
    }
    default_architecture(kind)
}

/// The nested two-piece spec for the four data-carrying two-piece variants.
pub(crate) fn two_piece_of(architecture: &EnclosureArchitecture) -> Option<TwoPieceSpec> {
    match architecture {
        EnclosureArchitecture::TopMount { two_piece }
        | EnclosureArchitecture::BottomMount { two_piece }
        | EnclosureArchitecture::IntegratedPlate { two_piece } => Some(two_piece.clone()),
        EnclosureArchitecture::TwoPiece { spec } => Some(spec.clone()),
        _ => None,
    }
}

#[cfg(test)]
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

#[cfg(test)]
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
pub(crate) enum CaseStyle {
    Tray,
    TwoPiece,
    Sandwich,
    Shell,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MountStyle {
    Tray,
    TopMount,
    BottomMount,
    Gasket,
    Rigid,
    Sandwich,
    TwoPiece,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlateDesign {
    Separate,
    Integrated,
    Plateless,
}

pub(crate) fn construction_axes(
    architecture: &EnclosureArchitecture,
) -> (CaseStyle, MountStyle, PlateDesign) {
    match architecture {
        EnclosureArchitecture::Tray { .. } => {
            (CaseStyle::Tray, MountStyle::Tray, PlateDesign::Separate)
        }
        EnclosureArchitecture::TopMount { .. } => (
            CaseStyle::TwoPiece,
            MountStyle::TopMount,
            PlateDesign::Separate,
        ),
        EnclosureArchitecture::BottomMount { .. } => (
            CaseStyle::TwoPiece,
            MountStyle::BottomMount,
            PlateDesign::Separate,
        ),
        EnclosureArchitecture::IntegratedPlate { .. } => (
            CaseStyle::TwoPiece,
            MountStyle::TopMount,
            PlateDesign::Integrated,
        ),
        EnclosureArchitecture::TwoPiece { .. } => (
            CaseStyle::TwoPiece,
            MountStyle::TwoPiece,
            PlateDesign::Separate,
        ),
        EnclosureArchitecture::Gasket { plate_mode, .. } => (
            CaseStyle::TwoPiece,
            MountStyle::Gasket,
            match plate_mode {
                PlateMode::Plated => PlateDesign::Separate,
                PlateMode::Plateless => PlateDesign::Plateless,
            },
        ),
        EnclosureArchitecture::Sandwich { .. } => (
            CaseStyle::Sandwich,
            MountStyle::Sandwich,
            PlateDesign::Separate,
        ),
        EnclosureArchitecture::Rigid {
            integrated_plate_frame,
            ..
        } => (
            CaseStyle::Shell,
            MountStyle::Rigid,
            if *integrated_plate_frame {
                PlateDesign::Integrated
            } else {
                PlateDesign::Separate
            },
        ),
    }
}

pub(crate) fn with_case_style(
    current: &EnclosureArchitecture,
    style: CaseStyle,
) -> EnclosureArchitecture {
    if construction_axes(current).0 == style {
        return current.clone();
    }
    match style {
        CaseStyle::Tray => default_tray(),
        CaseStyle::TwoPiece => EnclosureArchitecture::TopMount {
            two_piece: two_piece_of(current).unwrap_or_else(default_two_piece),
        },
        CaseStyle::Sandwich => default_sandwich(),
        CaseStyle::Shell => default_rigid(),
    }
}

/// Current tray settings when the architecture is a tray, else the defaults a
/// fresh tray starts from.
pub(crate) fn tray_settings_of(architecture: &EnclosureArchitecture) -> (TrayProfile, Option<f64>) {
    match architecture {
        EnclosureArchitecture::Tray {
            profile,
            rim_height_mm,
        } => (*profile, *rim_height_mm),
        _ => (TrayProfile::default(), None),
    }
}

pub(crate) fn with_mount_style(
    current: &EnclosureArchitecture,
    mount: MountStyle,
) -> EnclosureArchitecture {
    let two_piece = || two_piece_of(current).unwrap_or_else(default_two_piece);
    match mount {
        MountStyle::Tray => {
            let (profile, rim_height_mm) = tray_settings_of(current);
            EnclosureArchitecture::Tray {
                profile,
                rim_height_mm,
            }
        }
        MountStyle::TopMount => match current {
            EnclosureArchitecture::TopMount { .. } => current.clone(),
            _ => EnclosureArchitecture::TopMount {
                two_piece: two_piece(),
            },
        },
        MountStyle::BottomMount => match current {
            EnclosureArchitecture::BottomMount { .. } => current.clone(),
            _ => EnclosureArchitecture::BottomMount {
                two_piece: two_piece(),
            },
        },
        MountStyle::Gasket => match current {
            EnclosureArchitecture::Gasket { .. } => current.clone(),
            _ => default_gasket(),
        },
        MountStyle::Rigid => match current {
            EnclosureArchitecture::Rigid { .. } => current.clone(),
            _ => default_rigid(),
        },
        MountStyle::Sandwich => match current {
            EnclosureArchitecture::Sandwich { .. } => current.clone(),
            _ => default_sandwich(),
        },
        MountStyle::TwoPiece => match current {
            EnclosureArchitecture::TwoPiece { .. } => current.clone(),
            _ => EnclosureArchitecture::TwoPiece { spec: two_piece() },
        },
    }
}

pub(crate) fn with_plate_design(
    current: &EnclosureArchitecture,
    plate: PlateDesign,
) -> EnclosureArchitecture {
    match plate {
        PlateDesign::Separate => {
            let mut next = current.clone();
            match &mut next {
                EnclosureArchitecture::IntegratedPlate { two_piece } => {
                    return EnclosureArchitecture::TopMount {
                        two_piece: two_piece.clone(),
                    };
                }
                EnclosureArchitecture::Rigid {
                    integrated_plate_frame,
                    ..
                } => *integrated_plate_frame = false,
                EnclosureArchitecture::Gasket { plate_mode, .. } => {
                    *plate_mode = PlateMode::Plated;
                }
                _ => {}
            }
            next
        }
        PlateDesign::Integrated => match current {
            EnclosureArchitecture::TopMount { two_piece }
            | EnclosureArchitecture::BottomMount { two_piece }
            | EnclosureArchitecture::TwoPiece { spec: two_piece }
            | EnclosureArchitecture::IntegratedPlate { two_piece } => {
                EnclosureArchitecture::IntegratedPlate {
                    two_piece: two_piece.clone(),
                }
            }
            EnclosureArchitecture::Rigid { .. } => {
                let mut next = current.clone();
                if let EnclosureArchitecture::Rigid {
                    integrated_plate_frame,
                    ..
                } = &mut next
                {
                    *integrated_plate_frame = true;
                }
                next
            }
            EnclosureArchitecture::Gasket { two_piece, .. } => {
                EnclosureArchitecture::IntegratedPlate {
                    two_piece: two_piece.clone().unwrap_or_else(default_two_piece),
                }
            }
            EnclosureArchitecture::Tray { .. } | EnclosureArchitecture::Sandwich { .. } => {
                EnclosureArchitecture::IntegratedPlate {
                    two_piece: default_two_piece(),
                }
            }
        },
        PlateDesign::Plateless => {
            let mut next = if matches!(current, EnclosureArchitecture::Gasket { .. }) {
                current.clone()
            } else {
                default_gasket()
            };
            if let EnclosureArchitecture::Gasket {
                style,
                carrier,
                plate_mode,
                ..
            } = &mut next
            {
                *plate_mode = PlateMode::Plateless;
                if !EnclosureArchitecture::gasket_plate_mode_supported(
                    PlateMode::Plateless,
                    *carrier,
                    *style,
                ) {
                    *carrier = GasketCarrier::Pcb;
                    if !EnclosureArchitecture::gasket_style_supported_for_carrier(
                        *style,
                        GasketCarrier::Pcb,
                    ) {
                        *style = GasketStyle::PoronStrip;
                    }
                }
            }
            next
        }
    }
}

#[derive(Clone, PartialEq)]
pub(crate) struct ConstructionDraft {
    pub(crate) base_revision: u64,
    pub(crate) architecture: EnclosureArchitecture,
}

/// Single-authority construction (ADR-0043): tray profile and rim height live
/// inside `EnclosureArchitecture::Tray`, so one `SetArchitecture` patch carries
/// every construction change.
pub(crate) fn draft_patch(
    config: &MechanicalConfiguration,
    draft: &ConstructionDraft,
) -> Option<MechanicalSettingsPatch> {
    (draft.architecture != config.architecture)
        .then(|| MechanicalSettingsPatch::SetArchitecture(draft.architecture.clone()))
}

pub(crate) fn has_dependent_side_effects(preview: &MechanicalEditPreview) -> bool {
    preview.dependent_changes.iter().any(|change| {
        matches!(
            change,
            MechanicalDependentChange::TrayProfileReset
                | MechanicalDependentChange::TrayRimHeightReset
                | MechanicalDependentChange::IntegratedPlateFrameCleared
                | MechanicalDependentChange::AutoPlacedGasketTabs { .. }
                | MechanicalDependentChange::RemovedAutoGasketTabs { .. }
                | MechanicalDependentChange::ProcessNormalized { .. }
        )
    })
}

fn gasket_tab_region_breakdown(regions: &[GasketTabRegionSummary]) -> String {
    let entries: Vec<String> = regions
        .iter()
        .filter_map(
            |region| match (region.authored_count, region.mirrored_count) {
                (0, 0) => None,
                (authored, 0) => Some(format!("{authored} on {}", region.label)),
                (0, mirrored) => Some(format!("{mirrored} mirrored on {}", region.label)),
                (authored, mirrored) => Some(format!(
                    "{authored} + {mirrored} mirrored on {}",
                    region.label
                )),
            },
        )
        .collect();
    if entries.is_empty() {
        String::new()
    } else {
        format!(" ({})", entries.join(", "))
    }
}

fn format_gasket_tab_change(
    verb: &str,
    qualifier: &str,
    count: usize,
    regions: &[GasketTabRegionSummary],
    suffix: &str,
) -> String {
    let plural = if count == 1 { "" } else { "s" };
    let breakdown = gasket_tab_region_breakdown(regions);
    format!("{verb} {count} {qualifier}PCB gasket tab{plural}{breakdown}{suffix}")
}

pub(crate) fn dependent_change_summary(
    change: &MechanicalDependentChange,
    architecture: &EnclosureArchitecture,
) -> String {
    match change {
        MechanicalDependentChange::ArchitectureChanged => {
            let (case_style, mount_style, plate_design) = construction_axes(architecture);
            format!(
                "Construction becomes {} · {} ({})",
                visual_choice_label(&CASE_STYLE_CARDS, &case_style).unwrap_or("Case"),
                mount_style_label(mount_style),
                visual_choice_label(&PLATE_DESIGN_CARDS, &plate_design).unwrap_or("Plate"),
            )
        }
        MechanicalDependentChange::TrayProfileReset => {
            "Resets tray profile override to default (Recessed)".to_owned()
        }
        MechanicalDependentChange::TrayRimHeightReset => {
            "Resets custom tray rim height to automatic".to_owned()
        }
        MechanicalDependentChange::IntegratedPlateFrameCleared => {
            "Clears rigid integrated plate frame".to_owned()
        }
        MechanicalDependentChange::AutoPlacedGasketTabs { part_ids, regions } => {
            format_gasket_tab_change(
                "Auto-places",
                "",
                part_ids.len(),
                regions,
                " on board edges",
            )
        }
        MechanicalDependentChange::RemovedAutoGasketTabs { part_ids, regions } => {
            format_gasket_tab_change(
                "Removes",
                "auto-placed ",
                part_ids.len(),
                regions,
                "; hand-placed tabs are kept.",
            )
        }
        MechanicalDependentChange::ProcessNormalized { part_ids } => {
            format!("Updates layer processes ({})", part_ids.join(", "))
        }
    }
}

pub(super) fn preview_construction_patch(
    accepted: &AcceptedSnapshot,
    scope: &Scope,
    base_revision: u64,
    patch: &MechanicalSettingsPatch,
) -> Result<MechanicalEditPreview, String> {
    let edit = MechanicalEdit {
        target: crate::mechanical_target_for_scope(scope).0,
        change: patch.clone(),
        mounting_hole: None,
    };
    preview_edits(
        &accepted.document,
        &accepted.scene.board_contours,
        base_revision,
        &[edit],
    )
}

/// Submit against the revision the draft was staged on, not the current one.
pub(super) fn submit_draft_patch(send: Sender, patch: MechanicalSettingsPatch, base_revision: u64) {
    let mut identity = send.identity.peek().clone();
    identity.revision = base_revision;
    let field_id = super::MechanicalSettingsPatchExt::field_id(&patch);
    submit_settings_request(
        &identity,
        send.sequence,
        send.on_request,
        field_id,
        MechanicalSettingsEdit::Change(patch),
    );
}

fn layer_kind_options() -> Vec<(StackLayerKind, String)> {
    vec![
        (StackLayerKind::ClosedPlate, "Closed plate".into()),
        (StackLayerKind::OpenMidFrame, "Open mid frame".into()),
        (StackLayerKind::SwitchPlate, "Switch plate".into()),
        (StackLayerKind::Diffuser, "Diffuser".into()),
    ]
}

fn two_piece_commit<V: 'static>(
    send: Sender,
    architecture: &EnclosureArchitecture,
    mut apply: impl FnMut(&mut TwoPieceSpec, V) + 'static,
) -> impl FnMut(V) + 'static {
    send.arch_commit(architecture, move |arch, value| match arch {
        EnclosureArchitecture::TopMount { two_piece }
        | EnclosureArchitecture::BottomMount { two_piece }
        | EnclosureArchitecture::IntegratedPlate { two_piece }
        | EnclosureArchitecture::TwoPiece { spec: two_piece } => apply(two_piece, value),
        _ => {}
    })
}

fn layer_field_commit<V: 'static>(
    send: Sender,
    arch: &EnclosureArchitecture,
    id: &str,
    mut apply: impl FnMut(&mut StackLayerSpec, V) + 'static,
) -> impl FnMut(V) + 'static {
    let id = id.to_owned();
    send.arch_commit(arch, move |arch, value| {
        if let EnclosureArchitecture::Sandwich { layers } = arch
            && let Some(entry) = layers.iter_mut().find(|entry| entry.id == id)
        {
            apply(entry, value);
        }
    })
}

fn mount_style_label(mount: MountStyle) -> &'static str {
    match mount {
        MountStyle::Tray => "Tray",
        MountStyle::TopMount => "Top mount",
        MountStyle::BottomMount => "Bottom mount",
        MountStyle::Gasket => "Gasket",
        MountStyle::Rigid => "Rigid",
        MountStyle::Sandwich => "Sandwich",
        MountStyle::TwoPiece => "Clamped",
    }
}

/// Short "Case style · Mounting style" label for collapsed headers and the build summary.
pub(crate) fn construction_summary(config: &MechanicalConfiguration) -> String {
    let (case_style, mount_style, _) = construction_axes(&config.architecture);
    format!(
        "{} · {}",
        visual_choice_label(&CASE_STYLE_CARDS, &case_style).unwrap_or("Case"),
        mount_style_label(mount_style)
    )
}

/// Cross-section diagram for the case style of `config`; overlapping
/// two-piece and gasket shells show their telescoping section instead.
pub(crate) fn construction_diagram(config: &MechanicalConfiguration) -> CaseSectionDiagram {
    if let Some(overlap) = super::shell_joint::architecture_overlap(&config.architecture) {
        return super::shell_joint::joint_diagram(
            super::shell_joint::ExteriorJoint::Overlapping,
            overlap.seam_gasket.is_some(),
        );
    }
    let (case_style, ..) = construction_axes(&config.architecture);
    CASE_STYLE_CARDS
        .iter()
        .find_map(|card| (card.value == case_style).then_some(card.diagram))
        .unwrap_or(CaseSectionDiagram::Top)
}

const CASE_STYLE_CARDS: [VisualChoice<CaseStyle>; 4] = [
    VisualChoice::new(
        CaseStyle::Tray,
        "One-piece tray",
        "Single cavity shell with standoffs",
        CaseSectionDiagram::Tray,
    ),
    VisualChoice::new(
        CaseStyle::TwoPiece,
        "Two-piece",
        "Upper bezel & lower housing",
        CaseSectionDiagram::Top,
    ),
    VisualChoice::new(
        CaseStyle::Sandwich,
        "Stacked sandwich",
        "Layered perimeter plates",
        CaseSectionDiagram::Sandwich,
    ),
    VisualChoice::new(
        CaseStyle::Shell,
        "Open shell",
        "Rigid bottom shell or flat sheet",
        CaseSectionDiagram::BottomTray,
    ),
];

const MOUNT_STYLE_OPTIONS: [MountStyle; 7] = [
    MountStyle::Tray,
    MountStyle::TopMount,
    MountStyle::BottomMount,
    MountStyle::Gasket,
    MountStyle::Rigid,
    MountStyle::Sandwich,
    MountStyle::TwoPiece,
];

const PLATE_DESIGN_CARDS: [VisualChoice<PlateDesign>; 3] = [
    VisualChoice::new(
        PlateDesign::Separate,
        "Separate plate",
        "Switch plate sits above the PCB",
        CaseSectionDiagram::PlateFull,
    ),
    VisualChoice::new(
        PlateDesign::Integrated,
        "Integrated into case",
        "Plate is part of the top case",
        CaseSectionDiagram::Top,
    ),
    VisualChoice::new(
        PlateDesign::Plateless,
        "Plateless (PCB only)",
        "Switches mount directly in the PCB",
        CaseSectionDiagram::Plateless,
    ),
];

#[component]
fn RigidSection(architecture: EnclosureArchitecture, send: Sender) -> Element {
    let EnclosureArchitecture::Rigid {
        bottom_style,
        middle_frame,
        integrated_plate_frame,
    } = &architecture
    else {
        return rsx! {};
    };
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
        VisualChoicePicker::<MechanicalBottomStyle> {
            label: "Bottom construction",
            selected: Some(bottom_style.clone()),
            options: bottom_choices,
            on_select: send.arch_commit(&architecture, |arch, next| {
                if let EnclosureArchitecture::Rigid { bottom_style, .. } = arch {
                    *bottom_style = next;
                }
            }),
        }
        if *bottom_style == MechanicalBottomStyle::Sheet {
            ToggleField {
                label: "Add middle frame",
                checked: *middle_frame,
                on_commit: send.arch_commit(&architecture, |arch, enabled| {
                    if let EnclosureArchitecture::Rigid { middle_frame, .. } = arch {
                        *middle_frame = enabled;
                    }
                }),
            }
        }
        ToggleField {
            label: "Integrate plate frame into case",
            checked: *integrated_plate_frame,
            on_commit: send.arch_commit(&architecture, |arch, enabled| {
                if let EnclosureArchitecture::Rigid {
                    integrated_plate_frame,
                    ..
                } = arch
                {
                    *integrated_plate_frame = enabled;
                }
            }),
        }
    }
}

#[component]
fn TwoPieceSection(
    architecture: EnclosureArchitecture,
    two_piece: TwoPieceSpec,
    send: Sender,
) -> Element {
    let preview = try_use_context::<CaseParametricPreviewController>();
    rsx! {
        div { class: "od-field-row",
            {parametric_slider("Bezel top height", "mm", (0.0, Some(25.0), 0.5), two_piece.bezel_top_height, MechanicalPreviewPatch::BezelTopHeightMm, two_piece_commit(send, &architecture, |spec, v| spec.bezel_top_height = v), preview)}
            {number("Bezel margin", "mm", (0.0, None, 0.1), two_piece.bezel_margin, two_piece_commit(send, &architecture, |spec, v| spec.bezel_margin = v))}
        }
        if two_piece.blocker.is_none() {
            NumericField {
                label: "Bezel overhang",
                unit: "mm",
                value: two_piece.bezel_overhang,
                min: 0.0,
                step: 0.5,
                description: "Applies the largest inset that still leaves an opening; a warning reports when your value was reduced or has no further effect.",
                on_commit: two_piece_commit(send, &architecture, |spec, v| spec.bezel_overhang = v),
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
            {number("Parting seam Z", "mm", (-20.0, Some(20.0), 0.1), seam, two_piece_commit(send, &architecture, |spec, v| spec.parting_seam_z = Some(v)))}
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
                {number("Lip width", "mm", (0.2, Some(10.0), 0.1), lip.width, two_piece_commit(send, &architecture, |spec, v| {
                    if let Some(lip) = spec.lip.as_mut() {
                        lip.width = v;
                    }
                }))}
                {number("Lip height", "mm", (0.2, Some(10.0), 0.1), lip.height, two_piece_commit(send, &architecture, |spec, v| {
                    if let Some(lip) = spec.lip.as_mut() {
                        lip.height = v;
                    }
                }))}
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
            {number("Blocker gap", "mm", (0.0, Some(5.0), 0.1), blocker.gap_mm, two_piece_commit(send, &architecture, |spec, v| {
                if let Some(blocker) = spec.blocker.as_mut() {
                    blocker.gap_mm = v;
                }
            }))}
        }
        ExteriorJointSection {
            overlap: two_piece.overlap,
            on_commit: two_piece_commit(send, &architecture, |spec, v| spec.overlap = v),
        }
    }
}

#[component]
fn SandwichSection(
    switch_access_mm: f64,
    config: Rc<MechanicalConfiguration>,
    mounts: Rc<[super::part_mounting::PartMountingRow]>,
    send: Sender,
) -> Element {
    let EnclosureArchitecture::Sandwich { layers } = &config.architecture else {
        return rsx! {};
    };
    let arch = config.architecture.clone();
    rsx! {
        super::sandwich_top::ui::SandwichTopSection { config: config.clone(), mounts, switch_access_mm, send }
        for (index, layer) in layers.iter().cloned().enumerate() {
            ItemCard { key: "{layer.id}", title: format!("Layer {}", index + 1),
                SelectField::<StackLayerKind> {
                    label: "Layer kind",
                    value: layer.kind,
                    options: layer_kind_options(),
                    on_commit: layer_field_commit(send, &arch, &layer.id, |entry, kind| entry.kind = kind),
                }
                {number("Thickness", "mm", (0.1, Some(30.0), 0.1), layer.thickness, layer_field_commit(send, &arch, &layer.id, |entry, value| entry.thickness = value))}
                div { class: "od-field-row",
                    if index > 0 {
                        Button {
                            variant: ButtonVariant::Ghost,
                            size: ButtonSize::Sm,
                            aria_label: "Move layer {index + 1} up",
                            onclick: send.arch_commit(&arch, move |arch, _| {
                                if let EnclosureArchitecture::Sandwich { layers } = arch {
                                    *layers = moved_layer(layers, index, true);
                                }
                            }),
                            "Up"
                        }
                    }
                    if index + 1 < layers.len() {
                        Button {
                            variant: ButtonVariant::Ghost,
                            size: ButtonSize::Sm,
                            aria_label: "Move layer {index + 1} down",
                            onclick: send.arch_commit(&arch, move |arch, _| {
                                if let EnclosureArchitecture::Sandwich { layers } = arch {
                                    *layers = moved_layer(layers, index, false);
                                }
                            }),
                            "Down"
                        }
                    }
                    Button {
                        variant: ButtonVariant::Ghost,
                        size: ButtonSize::Sm,
                        disabled: layers.len() <= 1,
                        aria_label: "Remove layer {index + 1}",
                        onclick: {
                            let id = layer.id.clone();
                            send.arch_commit(&arch, move |arch, _| {
                                if let EnclosureArchitecture::Sandwich { layers } = arch {
                                    layers.retain(|entry| entry.id != id);
                                }
                            })
                        },
                        "Remove"
                    }
                }
            }
        }
        Button {
            variant: ButtonVariant::Secondary,
            onclick: send.arch_commit(&arch, |arch, _| {
                if let EnclosureArchitecture::Sandwich { layers } = arch {
                    let id = next_indexed_id("layer", layers, |l| &l.id);
                    layers.push(default_stack_layer(id));
                }
            }),
            "Add layer"
        }
    }
}

fn stage_axis<T: 'static>(
    active_arch: &EnclosureArchitecture,
    mut stage_or_commit: impl FnMut(EnclosureArchitecture) + 'static,
    next: fn(&EnclosureArchitecture, T) -> EnclosureArchitecture,
) -> impl FnMut(T) + 'static {
    let active_arch = active_arch.clone();
    move |value| stage_or_commit(next(&active_arch, value))
}

/// Unified construction editor shared by Setup and Case separating Case style,
/// Mounting style, and Plate design with revision-bound dependent-changes preview.
#[component]
pub(crate) fn ConstructionEditor(
    config: Rc<MechanicalConfiguration>,
    send: Sender,
    #[props(default = false)] compact: bool,
    #[props(default = true)] hydrated: bool,
    #[props(default = true)] editable: bool,
    #[props(default)] switch_access_mm: f64,
    #[props(default)] mounts: Rc<[super::part_mounting::PartMountingRow]>,
) -> Element {
    let store = try_use_app_store();
    let accepted = store.and_then(|s| s.accepted_snapshot());
    let scope = store
        .and_then(|s| s.scope.read().clone())
        .unwrap_or_else(|| send.identity.peek().scope.clone());
    let mut draft = use_signal(|| None::<ConstructionDraft>);
    use_effect(use_reactive((&scope,), move |_| {
        if draft.peek().is_some() {
            draft.set(None);
        }
    }));

    let current_draft = draft();
    let active_arch = current_draft
        .as_ref()
        .map_or_else(|| config.architecture.clone(), |d| d.architecture.clone());
    let (case_style, mount_style, plate_design) = construction_axes(&active_arch);

    let stage_or_commit = {
        let config = config.clone();
        let accepted = accepted.clone();
        let scope = scope.clone();
        move |next_arch: EnclosureArchitecture| {
            let base_revision = accepted
                .as_ref()
                .map_or(send.identity.peek().revision, |a| a.document.revision);
            let candidate = ConstructionDraft {
                base_revision,
                architecture: next_arch,
            };
            let Some(patch) = draft_patch(&config, &candidate) else {
                draft.set(None);
                return;
            };
            if compact || draft.peek().is_some() {
                draft.set(Some(candidate));
                return;
            }
            if let Some(snap) = accepted.as_ref() {
                match preview_construction_patch(snap, &scope, base_revision, &patch) {
                    Ok(preview) if has_dependent_side_effects(&preview) => {
                        draft.set(Some(candidate));
                        return;
                    }
                    Err(_) => {
                        draft.set(Some(candidate));
                        return;
                    }
                    Ok(_) => {}
                }
            }
            submit_draft_patch(send, patch, base_revision);
        }
    };

    let case_style_choices = CASE_STYLE_CARDS.to_vec();
    let mount_options: Vec<(MountStyle, String)> = MOUNT_STYLE_OPTIONS
        .into_iter()
        .map(|mount| (mount, mount_style_label(mount).to_owned()))
        .collect();
    let plate_options = PLATE_DESIGN_CARDS.to_vec();

    let preview_state = current_draft.as_ref().map(|d| {
        let patch = draft_patch(&config, d);
        let preview = accepted
            .as_ref()
            .zip(patch.as_ref())
            .map(|(snap, patch)| preview_construction_patch(snap, &scope, d.base_revision, patch));
        (d.clone(), patch, preview)
    });

    rsx! {
        div { class: "grid min-w-0 gap-3", "aria-label": "Case construction",
            VisualChoicePicker::<CaseStyle> {
                label: "Case style",
                selected: Some(case_style),
                options: case_style_choices,
                disabled: !editable,
                // The full panel's build summary already draws the case style.
                preview: compact,
                on_select: stage_axis(&active_arch, stage_or_commit.clone(), with_case_style),
            }
            SelectField::<MountStyle> {
                label: "Mounting style".to_owned(),
                value: mount_style,
                options: mount_options,
                disabled: !editable,
                on_commit: stage_axis(&active_arch, stage_or_commit.clone(), with_mount_style),
            }
            VisualChoicePicker::<PlateDesign> {
                label: "Plate design",
                selected: Some(plate_design),
                options: plate_options,
                disabled: !editable,
                on_select: stage_axis(&active_arch, stage_or_commit.clone(), with_plate_design),
            }
            if compact && matches!(active_arch, EnclosureArchitecture::Tray { .. }) {
                SelectField::<TrayProfile> {
                    label: "Tray profile".to_owned(),
                    value: tray_settings_of(&active_arch).0,
                    options: vec![
                        (TrayProfile::Recessed, "Recessed".to_owned()),
                        (TrayProfile::LowProfile, "Low-profile".to_owned()),
                    ],
                    disabled: !editable,
                    on_commit: {
                        let mut stage_or_commit = stage_or_commit.clone();
                        move |profile| stage_or_commit(tray_with_profile(profile))
                    },
                }
            }
            if compact
                && let EnclosureArchitecture::Gasket { carrier, .. } = active_arch
            {
                SelectField::<GasketCarrier> {
                    label: "Gasket carrier".to_owned(),
                    value: carrier,
                    options: vec![
                        (GasketCarrier::Plate, "Plate tabs".to_owned()),
                        (GasketCarrier::Pcb, "PCB tabs".to_owned()),
                    ],
                    disabled: !editable,
                    on_commit: stage_axis(&active_arch, stage_or_commit.clone(), with_carrier),
                }
            }
            if let Some((staged, patch, preview)) = preview_state {
                div { class: "od-relation-card grid gap-2", role: "region", aria_label: "Construction preview",
                    div { class: "flex items-center justify-between gap-2",
                        strong { class: "text-xs font-semibold", "Dependent changes" }
                        StatusBadge { label: "Preview".to_owned(), tone: StatusBadgeTone::Warn }
                    }
                    {
                        let (can_apply, apply_disabled) = match &preview {
                            Some(Err(_)) => (false, true),
                            Some(Ok(preview)) => (
                                true,
                                !editable || preview.disposition != MechanicalEditDisposition::Changed,
                            ),
                            None => (true, !editable || patch.is_none()),
                        };
                        rsx! {
                            match preview {
                                Some(Err(err)) => rsx! { Callout { variant: CalloutVariant::Warning, "{err}" } },
                                Some(Ok(preview)) if preview.dependent_changes.is_empty() => {
                                    rsx! { p { class: "od-hint", "Updates construction settings." } }
                                }
                                Some(Ok(preview)) => rsx! {
                                    ul { class: "m-0 grid gap-1 pl-4 text-xs text-muted-foreground",
                                        for (idx, change) in preview.dependent_changes.iter().enumerate() {
                                            li { key: "{idx}", "{dependent_change_summary(change, &staged.architecture)}" }
                                        }
                                    }
                                },
                                None => rsx! { p { class: "od-hint", "Ready to apply construction update." } },
                            }
                            div { class: "flex flex-wrap gap-2",
                                if can_apply {
                                    Button {
                                        variant: ButtonVariant::Default,
                                        size: ButtonSize::Sm,
                                        disabled: apply_disabled,
                                        onclick: move |_| {
                                            if let Some(patch) = patch.clone() {
                                                submit_draft_patch(send, patch, staged.base_revision);
                                            }
                                            draft.set(None);
                                        },
                                        "Apply"
                                    }
                                }
                                Button {
                                    variant: ButtonVariant::Secondary,
                                    size: ButtonSize::Sm,
                                    onclick: move |_| draft.set(None),
                                    "Discard"
                                }
                            }
                        }
                    }
                }
            }
            if !compact && hydrated {
                fieldset {
                    class: "case-construction-details",
                    aria_label: "Construction details",
                    disabled: !editable || current_draft.is_some(),
                    match &config.architecture {
                        EnclosureArchitecture::Tray {
                            profile,
                            rim_height_mm,
                        } => rsx! {
                            TraySection {
                                profile: *profile,
                                rim_height_mm: *rim_height_mm,
                                send,
                            }
                        },
                        EnclosureArchitecture::Gasket { .. } => {
                            let mut stage_for_gasket = stage_or_commit.clone();
                            rsx! {
                                GasketSection {
                                    architecture: config.architecture.clone(),
                                    send,
                                    on_architecture_change: move |next| {
                                        stage_for_gasket(next);
                                    },
                                }
                            }
                        }
                        EnclosureArchitecture::Rigid { .. } => rsx! {
                            RigidSection { architecture: config.architecture.clone(), send }
                        },
                        EnclosureArchitecture::TopMount { two_piece }
                        | EnclosureArchitecture::BottomMount { two_piece }
                        | EnclosureArchitecture::IntegratedPlate { two_piece }
                        | EnclosureArchitecture::TwoPiece { spec: two_piece } => rsx! {
                            TwoPieceSection {
                                architecture: config.architecture.clone(),
                                two_piece: two_piece.clone(),
                                send,
                            }
                        },
                        EnclosureArchitecture::Sandwich { .. } => {
                            rsx! { SandwichSection { config: config.clone(), mounts: mounts.clone(), switch_access_mm, send } }
                        }
                    }
                }
            }
        }
    }
}
