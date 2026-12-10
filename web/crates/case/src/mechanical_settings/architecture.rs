//! Enclosure architecture picker: kind selector plus the nested gasket,
//! two-piece, and sandwich editors. Every control commits a whole-struct
//! [`MechanicalSettingsPatch::SetArchitecture`] patch; the pure helpers below
//! keep current nested specs when the kind is unchanged and supply valid
//! defaults when it changes.
use super::gasket::{GasketSection, default_compression, with_carrier};
use super::tray::{TraySection, effective_tray_profile};
use super::visual_cards::{CaseSectionDiagram, VisualChoice, VisualChoiceGrid};
use super::{MechanicalSettingsEdit, MechanicalSettingsPatch, Sender, submit_settings_request};
use boardstudio_application::{AcceptedSnapshot, Scope};
use boardstudio_core_mechanical::mechanical::MechanicalEditDisposition;
use boardstudio_core_mechanical::mechanical::change::{MechanicalEdit, MechanicalTarget};
use boardstudio_core_mechanical::mechanical::edit::{
    GasketTabRegionSummary, MechanicalDependentChange, MechanicalEditPreview, preview_edits,
};
use boardstudio_model::model::{
    AlignmentLipSpec, BlockerSpec, CaseClosureSpec, EnclosureArchitecture, GasketCarrier,
    GasketStyle, MechanicalBottomStyle, MechanicalConfiguration, MechanicalMount, PlateMode,
    StackLayerKind, StackLayerSpec, TrayProfile, TwoPieceSpec,
};
use boardstudio_web_ui_model::try_use_app_store;
use boardstudio_web_ui_shared::inspector_fields::{NumericField, SelectField, ToggleField};
use boardstudio_web_ui_shared::inspector_primitives::{
    ChoiceRow, ChoiceStyle, ItemCard, StatusBadge, StatusBadgeTone, SubSection,
};
use boardstudio_web_ui_shared::ui::{
    button::{Button, ButtonSize, ButtonVariant},
    callout::{Callout, CalloutVariant},
};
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
        bezel_overhang: 2.0,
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
#[cfg(test)]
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

pub(crate) fn effective_architecture(config: &MechanicalConfiguration) -> EnclosureArchitecture {
    match &config.architecture {
        Some(arch) => arch.clone(),
        None => match effective_architecture_kind(config) {
            ArchitectureKind::Rigid => EnclosureArchitecture::Rigid {
                integrated_plate_frame: config.integrated_plate_frame,
                bottom_style: config.bottom_style.clone(),
                middle_frame: config.middle_frame.unwrap_or(false),
            },
            kind => default_architecture(kind).unwrap_or(EnclosureArchitecture::Tray),
        },
    }
}

pub(crate) fn construction_axes(
    architecture: &EnclosureArchitecture,
) -> (CaseStyle, MountStyle, PlateDesign) {
    match architecture {
        EnclosureArchitecture::Tray => (CaseStyle::Tray, MountStyle::Tray, PlateDesign::Separate),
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
        CaseStyle::Tray => EnclosureArchitecture::Tray,
        CaseStyle::TwoPiece => EnclosureArchitecture::TopMount {
            two_piece: two_piece_of(Some(current)).unwrap_or_else(default_two_piece),
        },
        CaseStyle::Sandwich => EnclosureArchitecture::Sandwich {
            layers: default_sandwich_layers(),
        },
        CaseStyle::Shell => EnclosureArchitecture::Rigid {
            integrated_plate_frame: false,
            bottom_style: Some(MechanicalBottomStyle::Shell),
            middle_frame: false,
        },
    }
}

pub(crate) fn with_mount_style(
    current: &EnclosureArchitecture,
    mount: MountStyle,
) -> EnclosureArchitecture {
    let two_piece = || two_piece_of(Some(current)).unwrap_or_else(default_two_piece);
    match mount {
        MountStyle::Tray => EnclosureArchitecture::Tray,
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
            _ => EnclosureArchitecture::Gasket {
                style: GasketStyle::PoronStrip,
                carrier: GasketCarrier::Plate,
                plate_mode: PlateMode::Plated,
                compression: None,
                closure: None,
                two_piece: None,
            },
        },
        MountStyle::Rigid => match current {
            EnclosureArchitecture::Rigid { .. } => current.clone(),
            _ => EnclosureArchitecture::Rigid {
                integrated_plate_frame: false,
                bottom_style: Some(MechanicalBottomStyle::Shell),
                middle_frame: false,
            },
        },
        MountStyle::Sandwich => match current {
            EnclosureArchitecture::Sandwich { .. } => current.clone(),
            _ => EnclosureArchitecture::Sandwich {
                layers: default_sandwich_layers(),
            },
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
        PlateDesign::Separate => match current {
            EnclosureArchitecture::IntegratedPlate { two_piece } => {
                EnclosureArchitecture::TopMount {
                    two_piece: two_piece.clone(),
                }
            }
            EnclosureArchitecture::Rigid {
                bottom_style,
                middle_frame,
                ..
            } => EnclosureArchitecture::Rigid {
                integrated_plate_frame: false,
                bottom_style: bottom_style.clone(),
                middle_frame: *middle_frame,
            },
            EnclosureArchitecture::Gasket {
                style,
                carrier,
                compression,
                closure,
                two_piece,
                ..
            } => EnclosureArchitecture::Gasket {
                style: *style,
                carrier: *carrier,
                plate_mode: PlateMode::Plated,
                compression: compression.clone(),
                closure: closure.clone(),
                two_piece: two_piece.clone(),
            },
            other => other.clone(),
        },
        PlateDesign::Integrated => match current {
            EnclosureArchitecture::TopMount { two_piece }
            | EnclosureArchitecture::BottomMount { two_piece }
            | EnclosureArchitecture::TwoPiece { spec: two_piece }
            | EnclosureArchitecture::IntegratedPlate { two_piece } => {
                EnclosureArchitecture::IntegratedPlate {
                    two_piece: two_piece.clone(),
                }
            }
            EnclosureArchitecture::Rigid {
                bottom_style,
                middle_frame,
                ..
            } => EnclosureArchitecture::Rigid {
                integrated_plate_frame: true,
                bottom_style: bottom_style.clone(),
                middle_frame: *middle_frame,
            },
            EnclosureArchitecture::Gasket { two_piece, .. } => {
                EnclosureArchitecture::IntegratedPlate {
                    two_piece: two_piece.clone().unwrap_or_else(default_two_piece),
                }
            }
            EnclosureArchitecture::Tray | EnclosureArchitecture::Sandwich { .. } => {
                EnclosureArchitecture::IntegratedPlate {
                    two_piece: default_two_piece(),
                }
            }
        },
        PlateDesign::Plateless => match current {
            EnclosureArchitecture::Gasket {
                style,
                carrier,
                compression,
                closure,
                two_piece,
                ..
            } => {
                let (next_carrier, next_style) =
                    if EnclosureArchitecture::gasket_plate_mode_supported(
                        PlateMode::Plateless,
                        *carrier,
                        *style,
                    ) {
                        (*carrier, *style)
                    } else {
                        let next_style =
                            if EnclosureArchitecture::gasket_style_supported_for_carrier(
                                *style,
                                GasketCarrier::Pcb,
                            ) {
                                *style
                            } else {
                                GasketStyle::PoronStrip
                            };
                        (GasketCarrier::Pcb, next_style)
                    };
                EnclosureArchitecture::Gasket {
                    style: next_style,
                    carrier: next_carrier,
                    plate_mode: PlateMode::Plateless,
                    compression: compression.clone(),
                    closure: closure.clone(),
                    two_piece: two_piece.clone(),
                }
            }
            _ => EnclosureArchitecture::Gasket {
                style: GasketStyle::PoronStrip,
                carrier: GasketCarrier::Pcb,
                plate_mode: PlateMode::Plateless,
                compression: Some(default_compression()),
                closure: Some(CaseClosureSpec::Screws { hardware_id: None }),
                two_piece: None,
            },
        },
    }
}

#[derive(Clone, PartialEq)]
pub(crate) struct ConstructionDraft {
    pub(crate) base_revision: u64,
    pub(crate) architecture: EnclosureArchitecture,
    pub(crate) tray_profile: Option<TrayProfile>,
    pub(crate) tray_rim_height: Option<f64>,
}

pub(crate) fn draft_patches(
    config: &MechanicalConfiguration,
    draft: &ConstructionDraft,
) -> Vec<MechanicalSettingsPatch> {
    let mut patches = Vec::new();
    let current_arch = effective_architecture(config);
    let arch_changed = draft.architecture != current_arch
        || (config.architecture.is_none() && draft.architecture != EnclosureArchitecture::Tray);
    if arch_changed {
        patches.push(MechanicalSettingsPatch::SetArchitecture(Some(
            draft.architecture.clone(),
        )));
    }
    if draft.architecture == EnclosureArchitecture::Tray {
        let mut current_profile = if arch_changed {
            None
        } else {
            config.tray_profile
        };
        let mut current_rim = if arch_changed {
            None
        } else {
            config.tray_rim_height
        };
        if draft.tray_profile != current_profile
            && let Some(profile) = draft.tray_profile
        {
            patches.push(MechanicalSettingsPatch::SetTrayProfile(profile));
            current_profile = Some(profile);
            current_rim = None;
        }
        let _ = current_profile;
        if draft.tray_rim_height != current_rim {
            patches.push(MechanicalSettingsPatch::SetTrayRimHeight(
                draft.tray_rim_height,
            ));
        }
    }
    patches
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

fn mount_name(mount: &MechanicalMount) -> &'static str {
    match mount {
        MechanicalMount::Tray => "Tray",
        MechanicalMount::Rigid => "Rigid",
        MechanicalMount::Gasket => "Gasket",
    }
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

pub(crate) fn dependent_change_summary(
    change: &MechanicalDependentChange,
    architecture: &EnclosureArchitecture,
) -> String {
    match change {
        MechanicalDependentChange::ArchitectureChanged => {
            let (case_style, mount_style, plate_design) = construction_axes(architecture);
            format!(
                "Construction becomes {} · {} ({})",
                case_style_label(case_style),
                mount_style_label(mount_style),
                plate_design_label(plate_design)
            )
        }
        MechanicalDependentChange::MountChanged { from, to } => {
            format!("Mount changes: {} -> {}", mount_name(from), mount_name(to))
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
            let breakdown = gasket_tab_region_breakdown(regions);
            format!(
                "Auto-places {} PCB gasket tab{}{} on board edges",
                part_ids.len(),
                if part_ids.len() == 1 { "" } else { "s" },
                breakdown
            )
        }
        MechanicalDependentChange::RemovedAutoGasketTabs { part_ids, regions } => {
            let breakdown = gasket_tab_region_breakdown(regions);
            format!(
                "Removes {} auto-placed PCB gasket tab{}{}; hand-placed tabs are kept.",
                part_ids.len(),
                if part_ids.len() == 1 { "" } else { "s" },
                breakdown
            )
        }
        MechanicalDependentChange::ProcessNormalized { part_ids } => {
            format!("Updates layer processes ({})", part_ids.join(", "))
        }
    }
}

fn target_for_scope(scope: &Scope) -> MechanicalTarget {
    match &scope.instance_id {
        Some(instance_id) => MechanicalTarget::Instance {
            instance_id: instance_id.clone(),
        },
        None => MechanicalTarget::Board {
            board_id: scope.board_id.clone(),
        },
    }
}

fn preview_construction_patches(
    accepted: &AcceptedSnapshot,
    scope: &Scope,
    base_revision: u64,
    patches: &[MechanicalSettingsPatch],
) -> Result<MechanicalEditPreview, String> {
    let target = target_for_scope(scope);
    let edits: Vec<MechanicalEdit> = patches
        .iter()
        .cloned()
        .map(|change| MechanicalEdit {
            target: target.clone(),
            change,
            mounting_hole: None,
        })
        .collect();
    preview_edits(
        &accepted.document,
        &accepted.scene.board_contours,
        base_revision,
        &edits,
    )
}

fn submit_patches(
    send: Sender,
    mut patches: Vec<MechanicalSettingsPatch>,
    expected_revision: Option<u64>,
) {
    let mut identity = send.identity.peek().clone();
    if let Some(revision) = expected_revision {
        identity.revision = revision;
    }
    match patches.len() {
        0 => {}
        1 => {
            if let Some(patch) = patches.pop() {
                let field_id = super::MechanicalSettingsPatchExt::field_id(&patch);
                submit_settings_request(
                    &identity,
                    send.sequence,
                    send.on_request,
                    field_id,
                    MechanicalSettingsEdit::Change(patch),
                );
            }
        }
        _ => {
            let field_id = patches.first().map_or_else(
                || "SetArchitecture".to_owned(),
                super::MechanicalSettingsPatchExt::field_id,
            );
            submit_settings_request(
                &identity,
                send.sequence,
                send.on_request,
                field_id,
                MechanicalSettingsEdit::Sequence(patches),
            );
        }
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

fn case_style_label(style: CaseStyle) -> &'static str {
    match style {
        CaseStyle::Tray => "One-piece tray",
        CaseStyle::TwoPiece => "Two-piece",
        CaseStyle::Sandwich => "Stacked sandwich",
        CaseStyle::Shell => "Open shell",
    }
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

fn plate_design_label(plate: PlateDesign) -> &'static str {
    match plate {
        PlateDesign::Separate => "Separate plate",
        PlateDesign::Integrated => "Integrated into case",
        PlateDesign::Plateless => "Plateless (PCB only)",
    }
}

const CASE_STYLE_CARDS: [(CaseStyle, &str, &str, CaseSectionDiagram); 4] = [
    (
        CaseStyle::Tray,
        "One-piece tray",
        "Single cavity shell with standoffs",
        CaseSectionDiagram::Tray,
    ),
    (
        CaseStyle::TwoPiece,
        "Two-piece",
        "Upper bezel & lower housing",
        CaseSectionDiagram::Top,
    ),
    (
        CaseStyle::Sandwich,
        "Stacked sandwich",
        "Layered perimeter plates",
        CaseSectionDiagram::Sandwich,
    ),
    (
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

const PLATE_DESIGN_OPTIONS: [PlateDesign; 3] = [
    PlateDesign::Separate,
    PlateDesign::Integrated,
    PlateDesign::Plateless,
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
        if two_piece.blocker.is_none() {
            NumericField {
                label: "Bezel overhang",
                unit: "mm",
                value: two_piece.bezel_overhang,
                min: 0.0,
                max: 10.0,
                step: 0.5,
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

/// Unified construction editor shared by Setup and Case separating Case style,
/// Mounting style, and Plate design with revision-bound dependent-changes preview.
#[component]
pub(crate) fn ConstructionEditor(
    config: Rc<MechanicalConfiguration>,
    send: Sender,
    #[props(default = false)] compact: bool,
    #[props(default = true)] hydrated: bool,
    #[props(default = true)] editable: bool,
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
    let active_arch = current_draft.as_ref().map_or_else(
        || effective_architecture(&config),
        |d| d.architecture.clone(),
    );
    let active_tray_profile = current_draft
        .as_ref()
        .map_or(config.tray_profile, |d| d.tray_profile);
    let tray_rim = config.tray_rim_height;
    let (case_style, mount_style, plate_design) = construction_axes(&active_arch);

    let stage_or_commit = {
        let config = config.clone();
        let accepted = accepted.clone();
        let scope = scope.clone();
        move |next_arch: EnclosureArchitecture,
              next_tray_profile: Option<TrayProfile>,
              next_tray_rim_height: Option<f64>| {
            let base_revision = accepted
                .as_ref()
                .map_or(send.identity.peek().revision, |a| a.document.revision);
            let candidate = ConstructionDraft {
                base_revision,
                architecture: next_arch,
                tray_profile: next_tray_profile,
                tray_rim_height: next_tray_rim_height,
            };
            let patches = draft_patches(&config, &candidate);
            if patches.is_empty() {
                draft.set(None);
                return;
            }
            if compact || draft.peek().is_some() {
                draft.set(Some(candidate));
                return;
            }
            if let Some(snap) = accepted.as_ref() {
                match preview_construction_patches(snap, &scope, base_revision, &patches) {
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
            submit_patches(send, patches, Some(base_revision));
        }
    };

    let case_style_choices: Vec<VisualChoice<CaseStyle>> = CASE_STYLE_CARDS
        .into_iter()
        .map(|(style, label, detail, diagram)| {
            VisualChoice::new(style, label, detail, diagram).with_aria_label(label)
        })
        .collect();
    let case_style_row: Vec<(CaseStyle, String)> = CASE_STYLE_CARDS
        .into_iter()
        .map(|(style, label, _, _)| (style, label.to_owned()))
        .collect();
    let mount_options: Vec<(MountStyle, String)> = MOUNT_STYLE_OPTIONS
        .into_iter()
        .map(|mount| (mount, mount_style_label(mount).to_owned()))
        .collect();
    let plate_options: Vec<(PlateDesign, String)> = PLATE_DESIGN_OPTIONS
        .into_iter()
        .map(|plate| (plate, plate_design_label(plate).to_owned()))
        .collect();

    let preview_state = current_draft.as_ref().map(|d| {
        let patches = draft_patches(&config, d);
        let preview = accepted
            .as_ref()
            .map(|snap| preview_construction_patches(snap, &scope, d.base_revision, &patches));
        (d.clone(), patches, preview)
    });

    rsx! {
        div { class: "grid min-w-0 gap-3", "aria-label": "Case construction",
            if compact {
                div { class: "case-option-group",
                    div { class: "case-option-intro",
                        span { "Case style" }
                        small { "Overall enclosure shell form" }
                    }
                    ChoiceRow::<CaseStyle> {
                        aria_label: "Case style".to_owned(),
                        value: case_style,
                        options: case_style_row,
                        wrap: true,
                        disabled: !editable,
                        choice_style: ChoiceStyle::Mode,
                        on_select: {
                            let active_arch = active_arch.clone();
                            let mut stage_or_commit = stage_or_commit.clone();
                            move |style| {
                                let next_arch = with_case_style(&active_arch, style);
                                let (profile, rim) = if next_arch == EnclosureArchitecture::Tray {
                                    (None, None)
                                } else {
                                    (active_tray_profile, tray_rim)
                                };
                                stage_or_commit(next_arch, profile, rim);
                            }
                        },
                    }
                }
            } else {
                VisualChoiceGrid::<CaseStyle> {
                    label: "Case style",
                    hint: "Overall enclosure shell form",
                    selected: Some(case_style),
                    options: case_style_choices,
                    on_select: {
                        let active_arch = active_arch.clone();
                        let mut stage_or_commit = stage_or_commit.clone();
                        move |style| {
                            let next_arch = with_case_style(&active_arch, style);
                            let (profile, rim) = if next_arch == EnclosureArchitecture::Tray {
                                (None, None)
                            } else {
                                (active_tray_profile, tray_rim)
                            };
                            stage_or_commit(next_arch, profile, rim);
                        }
                    },
                }
            }
            div { class: "case-option-group",
                div { class: "case-option-intro",
                    span { "Mounting style" }
                    small { "How the plate and PCB are held" }
                }
                ChoiceRow::<MountStyle> {
                    aria_label: "Mounting style".to_owned(),
                    value: mount_style,
                    options: mount_options,
                    wrap: true,
                    disabled: !editable,
                    choice_style: ChoiceStyle::Mode,
                    on_select: {
                        let active_arch = active_arch.clone();
                        let mut stage_or_commit = stage_or_commit.clone();
                        move |mount| {
                            let next_arch = with_mount_style(&active_arch, mount);
                            let (profile, rim) = if next_arch == EnclosureArchitecture::Tray {
                                (None, None)
                            } else {
                                (active_tray_profile, tray_rim)
                            };
                            stage_or_commit(next_arch, profile, rim);
                        }
                    },
                }
            }
            div { class: "case-option-group",
                div { class: "case-option-intro",
                    span { "Plate design" }
                    small { "Separate switch plate, bezel-integrated, or plateless" }
                }
                ChoiceRow::<PlateDesign> {
                    aria_label: "Plate design".to_owned(),
                    value: plate_design,
                    options: plate_options,
                    wrap: true,
                    disabled: !editable,
                    choice_style: ChoiceStyle::Mode,
                    on_select: {
                        let active_arch = active_arch.clone();
                        let mut stage_or_commit = stage_or_commit.clone();
                        move |plate| {
                            let next_arch = with_plate_design(&active_arch, plate);
                            stage_or_commit(next_arch, active_tray_profile, tray_rim);
                        }
                    },
                }
            }
            if compact && matches!(active_arch, EnclosureArchitecture::Tray) {
                div { class: "case-option-group",
                    div { class: "case-option-intro",
                        span { "Tray profile" }
                        small { "Rim wall height around the switch plate" }
                    }
                    ChoiceRow::<TrayProfile> {
                        aria_label: "Tray profile".to_owned(),
                        value: effective_tray_profile(active_tray_profile),
                        options: vec![
                            (TrayProfile::Recessed, "Recessed".to_owned()),
                            (TrayProfile::LowProfile, "Low-profile".to_owned()),
                        ],
                        disabled: !editable,
                        choice_style: ChoiceStyle::Mode,
                        on_select: {
                            let active_arch = active_arch.clone();
                            let mut stage_or_commit = stage_or_commit.clone();
                            move |profile| {
                                stage_or_commit(active_arch.clone(), Some(profile), None);
                            }
                        },
                    }
                }
            }
            if compact
                && let EnclosureArchitecture::Gasket { carrier, .. } = active_arch
            {
                div { class: "case-option-group",
                    div { class: "case-option-intro",
                        span { "Gasket carrier" }
                        small { "What carries the perimeter gasket tabs" }
                    }
                    ChoiceRow::<GasketCarrier> {
                        aria_label: "Gasket carrier".to_owned(),
                        value: carrier,
                        options: vec![
                            (GasketCarrier::Plate, "Plate tabs".to_owned()),
                            (GasketCarrier::Pcb, "PCB tabs".to_owned()),
                        ],
                        disabled: !editable,
                        choice_style: ChoiceStyle::Mode,
                        on_select: {
                            let active_arch = active_arch.clone();
                            let mut stage_or_commit = stage_or_commit.clone();
                            move |next_carrier| {
                                let next_arch = with_carrier(&active_arch, next_carrier);
                                stage_or_commit(next_arch, active_tray_profile, tray_rim);
                            }
                        },
                    }
                }
            }
            if let Some((staged, patches, preview)) = preview_state {
                div { class: "od-relation-card grid gap-2", role: "region", aria_label: "Construction preview",
                    div { class: "flex items-center justify-between gap-2",
                        strong { class: "text-xs font-semibold", "Dependent changes" }
                        StatusBadge { label: "Preview".to_owned(), tone: StatusBadgeTone::Warn }
                    }
                    match preview {
                        Some(Err(err)) => rsx! {
                            Callout { variant: CalloutVariant::Warning, "{err}" }
                            div { class: "flex flex-wrap gap-2",
                                Button {
                                    variant: ButtonVariant::Secondary,
                                    size: ButtonSize::Sm,
                                    onclick: move |_| draft.set(None),
                                    "Discard"
                                }
                            }
                        },
                        Some(Ok(preview)) => rsx! {
                            if preview.dependent_changes.is_empty() {
                                p { class: "od-hint", "Updates construction settings." }
                            } else {
                                ul { class: "m-0 grid gap-1 pl-4 text-xs text-muted-foreground",
                                    for (idx, change) in preview.dependent_changes.iter().enumerate() {
                                        li { key: "{idx}", "{dependent_change_summary(change, &staged.architecture)}" }
                                    }
                                }
                            }
                            div { class: "flex flex-wrap gap-2",
                                Button {
                                    variant: ButtonVariant::Default,
                                    size: ButtonSize::Sm,
                                    disabled: !editable || preview.disposition != MechanicalEditDisposition::Changed,
                                    onclick: move |_| {
                                        submit_patches(
                                            send,
                                            patches.clone(),
                                            Some(staged.base_revision),
                                        );
                                        draft.set(None);
                                    },
                                    "Apply"
                                }
                                Button {
                                    variant: ButtonVariant::Secondary,
                                    size: ButtonSize::Sm,
                                    onclick: move |_| draft.set(None),
                                    "Discard"
                                }
                            }
                        },
                        None => rsx! {
                            p { class: "od-hint", "Ready to apply construction update." }
                            div { class: "flex flex-wrap gap-2",
                                Button {
                                    variant: ButtonVariant::Default,
                                    size: ButtonSize::Sm,
                                    disabled: !editable || patches.is_empty(),
                                    onclick: move |_| {
                                        submit_patches(
                                            send,
                                            patches.clone(),
                                            Some(staged.base_revision),
                                        );
                                        draft.set(None);
                                    },
                                    "Apply"
                                }
                                Button {
                                    variant: ButtonVariant::Secondary,
                                    size: ButtonSize::Sm,
                                    onclick: move |_| draft.set(None),
                                    "Discard"
                                }
                            }
                        },
                    }
                }
            }
            if !compact && hydrated {
                SubSection { title: "Construction details".to_owned(),
                    fieldset {
                        class: "m-0 grid min-w-0 gap-2.5 border-0 p-0",
                        disabled: !editable || current_draft.is_some(),
                        match effective_architecture_kind(&config) {
                            ArchitectureKind::Tray => rsx! {
                                TraySection {
                                    tray_profile: config.tray_profile,
                                    tray_rim_height: config.tray_rim_height,
                                    send,
                                }
                            },
                            ArchitectureKind::Gasket => {
                                let gasket_arch = match config.architecture.as_ref() {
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
                                let tray_profile = config.tray_profile;
                                let tray_rim_height = config.tray_rim_height;
                                let mut stage_for_gasket = stage_or_commit.clone();
                                rsx! {
                                    GasketSection {
                                        architecture: gasket_arch,
                                        send,
                                        on_architecture_change: move |next| {
                                            stage_for_gasket(next, tray_profile, tray_rim_height);
                                        },
                                    }
                                }
                            }
                            ArchitectureKind::Rigid => rsx! { RigidSection { config: config.clone(), send } },
                            ArchitectureKind::TopMount
                            | ArchitectureKind::BottomMount
                            | ArchitectureKind::IntegratedPlate
                            | ArchitectureKind::TwoPiece => {
                                if let Some(two_piece) = two_piece_of(config.architecture.as_ref()) {
                                    rsx! { TwoPieceSection { architecture: config.architecture.clone(), two_piece, send } }
                                } else {
                                    rsx! {}
                                }
                            }
                            ArchitectureKind::Sandwich => {
                                if let Some(arch) = config.architecture.clone() {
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
