//! Shared exterior joint (Flush / Overlapping) controls for rigid/two-piece
//! and gasket constructions.
//!
//! The joint edits `TwoPieceSpec.overlap` through whole-struct
//! [`MechanicalSettingsPatch::SetArchitecture`] patches: `None` keeps the
//! existing flush seam (omitted in v10 JSON), `Some` drops a telescoping top
//! shroud outside the bottom skeleton walls with adjustable drop, skirt
//! thickness, clearances and an optional seam gasket. Gasket architectures
//! carry their spec on `EnclosureArchitecture::Gasket::two_piece`, so enabling
//! Overlapping there adopts the shared two-piece defaults.
use super::architecture::default_two_piece;
use super::visual_cards::CaseSectionDiagram;
use boardstudio_model::model::{
    EnclosureArchitecture, SeamGasketSpec, ShellOverlapSpec, TwoPieceSpec,
};

/// Exterior shell joint: flush parting seam or overlapping top shroud.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExteriorJoint {
    Flush,
    Overlapping,
}

pub(crate) fn joint_of(overlap: Option<&ShellOverlapSpec>) -> ExteriorJoint {
    if overlap.is_some() {
        ExteriorJoint::Overlapping
    } else {
        ExteriorJoint::Flush
    }
}

/// Fresh overlapping spec: 4 mm drop, 2 mm skirt, 0.3 mm radial and 0.5 mm
/// edge clearance, seam gasket off (matches the compiler fixtures).
pub(crate) fn default_overlap() -> ShellOverlapSpec {
    ShellOverlapSpec {
        drop_mm: 4.0,
        skirt_thickness_mm: 2.0,
        radial_clearance_mm: 0.3,
        edge_clearance_mm: 0.5,
        seam_gasket: None,
    }
}

/// Fresh seam gasket: 0.8 mm thick, 1.0 mm wide (matches the compiler fixture).
pub(crate) fn default_seam_gasket() -> SeamGasketSpec {
    SeamGasketSpec {
        thickness_mm: 0.8,
        width_mm: 1.0,
    }
}

/// Applies a joint choice to the accepted overlap, preserving the accepted
/// dimensions when re-enabling Overlapping.
pub(crate) fn with_joint(
    overlap: Option<ShellOverlapSpec>,
    joint: ExteriorJoint,
) -> Option<ShellOverlapSpec> {
    match joint {
        ExteriorJoint::Flush => None,
        ExteriorJoint::Overlapping => Some(overlap.unwrap_or_else(default_overlap)),
    }
}

/// The nested two-piece spec of a gasket architecture, if it carries one.
pub(crate) fn gasket_two_piece_of(architecture: &EnclosureArchitecture) -> Option<TwoPieceSpec> {
    match architecture {
        EnclosureArchitecture::Gasket { two_piece, .. } => two_piece.clone(),
        _ => None,
    }
}

/// Writes the gasket exterior overlap in place, adopting the shared two-piece
/// defaults when Overlapping is enabled without a spec.
pub(crate) fn set_gasket_overlap(
    architecture: &mut EnclosureArchitecture,
    next: Option<ShellOverlapSpec>,
) {
    if let EnclosureArchitecture::Gasket { two_piece, .. } = architecture {
        match (two_piece, next) {
            (Some(spec), next) => spec.overlap = next,
            (slot @ None, Some(overlap)) => {
                *slot = Some(TwoPieceSpec {
                    overlap: Some(overlap),
                    ..default_two_piece()
                });
            }
            (None, None) => {}
        }
    }
}

/// The effective overlap of a two-piece or gasket architecture, if any.
pub(crate) fn architecture_overlap(
    architecture: &EnclosureArchitecture,
) -> Option<ShellOverlapSpec> {
    match architecture {
        EnclosureArchitecture::TopMount { two_piece }
        | EnclosureArchitecture::BottomMount { two_piece }
        | EnclosureArchitecture::IntegratedPlate { two_piece } => two_piece.overlap,
        EnclosureArchitecture::TwoPiece { spec } => spec.overlap,
        EnclosureArchitecture::Gasket { two_piece, .. } => {
            two_piece.as_ref().and_then(|spec| spec.overlap)
        }
        _ => None,
    }
}

/// Vertical section diagram for the joint, with the seam-gasket variant.
pub(crate) fn joint_diagram(joint: ExteriorJoint, seam_gasket: bool) -> CaseSectionDiagram {
    match (joint, seam_gasket) {
        (ExteriorJoint::Flush, _) => CaseSectionDiagram::Top,
        (ExteriorJoint::Overlapping, false) => CaseSectionDiagram::Overlap,
        (ExteriorJoint::Overlapping, true) => CaseSectionDiagram::OverlapGasket,
    }
}

pub(crate) mod ui {
    use super::super::controls::parametric_slider;
    use super::super::visual_cards::CaseSectionPreview;
    use super::{ExteriorJoint, default_seam_gasket, joint_diagram, joint_of, with_joint};
    use crate::parametric_preview::CaseParametricPreviewController;
    use boardstudio_model::model::ShellOverlapSpec;
    use boardstudio_web_runtime::MechanicalPreviewPatch;
    use boardstudio_web_ui_shared::inspector_fields::ToggleField;
    use boardstudio_web_ui_shared::inspector_primitives::{ChoiceRow, ChoiceStyle};
    use dioxus::prelude::*;

    /// Shared Flush / Overlapping editor. The caller owns the architecture
    /// commit; this component only translates joint edits to the next overlap.
    /// Dimension drags preview through the shared latest-wins controller and
    /// commit on release; without a controller they commit on release.
    #[component]
    pub(crate) fn ExteriorJointSection(
        overlap: Option<ShellOverlapSpec>,
        on_commit: EventHandler<Option<ShellOverlapSpec>>,
    ) -> Element {
        let preview = try_use_context::<CaseParametricPreviewController>();
        let joint = joint_of(overlap.as_ref());
        let gasket_on = overlap.is_some_and(|spec| spec.seam_gasket.is_some());
        let detail = match (joint, gasket_on) {
            (ExteriorJoint::Flush, _) => "Shells meet at a flush parting seam.",
            (ExteriorJoint::Overlapping, false) => {
                "Top shroud drops over the bottom skeleton walls."
            }
            (ExteriorJoint::Overlapping, true) => {
                "Top shroud drops over the bottom walls with a silicone seam gasket."
            }
        };
        rsx! {
            ChoiceRow::<ExteriorJoint> {
                aria_label: "Exterior joint".to_owned(),
                value: joint,
                options: vec![
                    (ExteriorJoint::Flush, "Flush".to_owned()),
                    (ExteriorJoint::Overlapping, "Overlapping".to_owned()),
                ],
                choice_style: ChoiceStyle::Mode,
                on_select: move |next: ExteriorJoint| {
                    on_commit.call(with_joint(overlap, next));
                },
            }
            CaseSectionPreview {
                diagram: joint_diagram(joint, gasket_on),
                detail: detail.to_owned(),
            }
            if let Some(spec) = overlap {
                {parametric_slider("Skirt drop", "mm", (0.5, Some(20.0), 0.5), spec.drop_mm, MechanicalPreviewPatch::OverlapDropMm, move |value| {
                    let mut next = spec;
                    next.drop_mm = value;
                    on_commit.call(Some(next));
                }, preview)}
                {parametric_slider("Skirt thickness", "mm", (1.0, Some(6.0), 0.1), spec.skirt_thickness_mm, MechanicalPreviewPatch::OverlapSkirtThicknessMm, move |value| {
                    let mut next = spec;
                    next.skirt_thickness_mm = value;
                    on_commit.call(Some(next));
                }, preview)}
                {parametric_slider("Radial clearance", "mm", (0.0, Some(2.0), 0.05), spec.radial_clearance_mm, MechanicalPreviewPatch::OverlapRadialClearanceMm, move |value| {
                    let mut next = spec;
                    next.radial_clearance_mm = value;
                    on_commit.call(Some(next));
                }, preview)}
                {parametric_slider("Edge clearance", "mm", (0.0, Some(2.0), 0.05), spec.edge_clearance_mm, MechanicalPreviewPatch::OverlapEdgeClearanceMm, move |value| {
                    let mut next = spec;
                    next.edge_clearance_mm = value;
                    on_commit.call(Some(next));
                }, preview)}
                ToggleField {
                    label: "Seam gasket",
                    checked: gasket_on,
                    on_commit: move |enabled: bool| {
                        let mut next = spec;
                        next.seam_gasket = enabled.then(default_seam_gasket);
                        on_commit.call(Some(next));
                    },
                }
                if let Some(gasket) = spec.seam_gasket {
                    {parametric_slider("Gasket thickness", "mm", (0.2, Some(2.0), 0.1), gasket.thickness_mm, MechanicalPreviewPatch::OverlapSeamGasketThicknessMm, move |value| {
                        let mut next = spec;
                        if let Some(gasket) = next.seam_gasket.as_mut() {
                            gasket.thickness_mm = value;
                        }
                        on_commit.call(Some(next));
                    }, preview)}
                    {parametric_slider("Gasket width", "mm", (0.5, Some(4.0), 0.1), gasket.width_mm, MechanicalPreviewPatch::OverlapSeamGasketWidthMm, move |value| {
                        let mut next = spec;
                        if let Some(gasket) = next.seam_gasket.as_mut() {
                            gasket.width_mm = value;
                        }
                        on_commit.call(Some(next));
                    }, preview)}
                }
            }
        }
    }
}
