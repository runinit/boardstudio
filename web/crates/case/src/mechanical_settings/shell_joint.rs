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
use boardstudio_model::model::{EnclosureArchitecture, SeamGasketSpec, ShellOverlapSpec, TwoPieceSpec};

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
    use super::{
        ExteriorJoint, default_seam_gasket, joint_diagram, joint_of, with_joint,
    };
    use super::super::visual_cards::CaseSectionPreview;
    use boardstudio_model::model::ShellOverlapSpec;
    use boardstudio_web_ui_shared::inspector_fields::{ParametricSliderField, ToggleField};
    use boardstudio_web_ui_shared::inspector_primitives::{
        ChoiceRow, ChoiceStyle,
    };
    use dioxus::prelude::*;

    /// Commit-only slider: live overlap preview needs a core preview patch the
    /// preview lane has not added yet, so drags commit on release like the
    /// setup-guide fallback instead of previewing through the viewport.
    fn joint_slider(
        label: &str,
        value: f64,
        min: f64,
        max: f64,
        step: f64,
        on_commit: impl FnMut(f64) + 'static,
    ) -> Element {
        rsx! {
            ParametricSliderField {
                key: "{label}",
                label: label.to_owned(),
                unit: "mm",
                value,
                min,
                max,
                step,
                on_preview: move |_: f64| {},
                on_commit,
                on_cancel: move |_| {},
            }
        }
    }

    /// Shared Flush / Overlapping editor. The caller owns the architecture
    /// commit; this component only translates joint edits to the next overlap.
    #[component]
    pub(crate) fn ExteriorJointSection(
        overlap: Option<ShellOverlapSpec>,
        on_commit: EventHandler<Option<ShellOverlapSpec>>,
    ) -> Element {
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
                {joint_slider("Skirt drop", spec.drop_mm, 0.5, 20.0, 0.5, move |value| {
                    let mut next = spec;
                    next.drop_mm = value;
                    on_commit.call(Some(next));
                })}
                {joint_slider("Skirt thickness", spec.skirt_thickness_mm, 1.0, 6.0, 0.1, move |value| {
                    let mut next = spec;
                    next.skirt_thickness_mm = value;
                    on_commit.call(Some(next));
                })}
                {joint_slider("Radial clearance", spec.radial_clearance_mm, 0.0, 2.0, 0.05, move |value| {
                    let mut next = spec;
                    next.radial_clearance_mm = value;
                    on_commit.call(Some(next));
                })}
                {joint_slider("Edge clearance", spec.edge_clearance_mm, 0.0, 2.0, 0.05, move |value| {
                    let mut next = spec;
                    next.edge_clearance_mm = value;
                    on_commit.call(Some(next));
                })}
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
                    {joint_slider("Gasket thickness", gasket.thickness_mm, 0.2, 2.0, 0.1, move |value| {
                        let mut next = spec;
                        if let Some(gasket) = next.seam_gasket.as_mut() {
                            gasket.thickness_mm = value;
                        }
                        on_commit.call(Some(next));
                    })}
                    {joint_slider("Gasket width", gasket.width_mm, 0.5, 4.0, 0.1, move |value| {
                        let mut next = spec;
                        if let Some(gasket) = next.seam_gasket.as_mut() {
                            gasket.width_mm = value;
                        }
                        on_commit.call(Some(next));
                    })}
                }
            }
        }
    }
}
