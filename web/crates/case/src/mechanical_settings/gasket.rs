//! Orthogonal gasket controls: carrier, style, plate mode, closure, and the
//! compression/travel stack. Every control commits a whole-struct
//! [`MechanicalSettingsPatch::SetArchitecture`] patch; the pure helpers below
//! keep the untouched axes stable when one axis changes.
use super::visual_cards::{CaseSectionDiagram, VisualChoice, VisualChoiceGrid};
use super::{MechanicalSettingsPatch, Sender};
use boardstudio_model::model::{
    CaseClosureSpec, EnclosureArchitecture, GasketCarrier, GasketCompressionSpec, GasketStyle,
    PlateMode,
};
use boardstudio_web_ui_shared::inspector_fields::{NumericField, ToggleField};
use boardstudio_web_ui_shared::inspector_primitives::KeyValueRow;
use dioxus::prelude::*;

/// Curated Poron default: 2.0 mm free at 15% preload (1.70 mm assembled) with
/// ±0.25/0.20 mm travel. Matches `GasketCompressionSpec::poron_default`.
pub(crate) fn default_compression() -> GasketCompressionSpec {
    GasketCompressionSpec::poron_default()
}

/// Cherish-75 magnetic closure default: Ø3×2 mm magnets with a 3.0 mm
/// interlocking step.
pub(crate) fn default_magnets() -> CaseClosureSpec {
    CaseClosureSpec::Magnets {
        diameter_mm: 3.0,
        depth_mm: 2.1,
        step_height_mm: 3.0,
        radial_clearance_mm: 0.15,
        min_per_half: 4,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClosureKind {
    Screws,
    Magnets,
    MagneticRails,
}

/// The closure the compiler builds: only `Magnets` and `MagneticRails` branch to
/// magnetic closures, so an absent or snap closure reads as outboard screws.
pub(crate) fn closure_kind(closure: Option<&CaseClosureSpec>) -> ClosureKind {
    match closure {
        Some(CaseClosureSpec::Magnets { .. }) => ClosureKind::Magnets,
        Some(CaseClosureSpec::MagneticRails { .. }) => ClosureKind::MagneticRails,
        _ => ClosureKind::Screws,
    }
}

/// Closure spec for `kind`, keeping tuned magnet dimensions, screw hardware, or
/// the curated defaults when the kind changes.
pub(crate) fn closure_for_kind(
    current: Option<&CaseClosureSpec>,
    kind: ClosureKind,
) -> CaseClosureSpec {
    match (current, kind) {
        (Some(existing @ CaseClosureSpec::Screws { .. }), ClosureKind::Screws) => existing.clone(),
        (Some(existing @ CaseClosureSpec::Magnets { .. }), ClosureKind::Magnets) => {
            existing.clone()
        }
        (Some(existing @ CaseClosureSpec::MagneticRails { .. }), ClosureKind::MagneticRails) => {
            existing.clone()
        }
        (_, ClosureKind::Screws) => CaseClosureSpec::Screws { hardware_id: None },
        (_, ClosureKind::Magnets) => default_magnets(),
        (_, ClosureKind::MagneticRails) => CaseClosureSpec::default_magnetic_rails(),
    }
}

#[cfg(test)]
pub(crate) fn plate_mode_options(
    carrier: GasketCarrier,
    style: GasketStyle,
) -> Vec<(PlateMode, String)> {
    [
        (PlateMode::Plated, "Plated"),
        (PlateMode::Plateless, "Plateless"),
    ]
    .into_iter()
    .filter(|(mode, _)| EnclosureArchitecture::gasket_plate_mode_supported(*mode, carrier, style))
    .map(|(mode, label)| (mode, label.into()))
    .collect()
}

#[cfg(test)]
pub(crate) fn gasket_options(carrier: GasketCarrier) -> Vec<(GasketStyle, String)> {
    [
        (GasketStyle::PoronStrip, "Poron strip"),
        (GasketStyle::GasketSock, "Gasket sock"),
        (GasketStyle::Tadpole, "Tadpole"),
        (GasketStyle::ORing, "O-ring"),
        (GasketStyle::LeafSpring, "Leaf spring"),
    ]
    .into_iter()
    .filter(|(style, _)| EnclosureArchitecture::gasket_style_supported_for_carrier(*style, carrier))
    .map(|(style, label)| (style, label.into()))
    .collect()
}

fn gasket_style_choices(carrier: GasketCarrier) -> Vec<VisualChoice<GasketStyle>> {
    [
        (
            GasketStyle::PoronStrip,
            "Poron strip",
            "Foam strip on top & bottom",
            CaseSectionDiagram::GasketPoron,
        ),
        (
            GasketStyle::GasketSock,
            "Gasket sock",
            "Silicone sleeve over tabs",
            CaseSectionDiagram::GasketSock,
        ),
        (
            GasketStyle::Tadpole,
            "Tadpole",
            "Silicone pin through plate",
            CaseSectionDiagram::Tadpole,
        ),
        (
            GasketStyle::ORing,
            "O-ring",
            "Perimeter silicone ring",
            CaseSectionDiagram::ORing,
        ),
        (
            GasketStyle::LeafSpring,
            "Leaf spring",
            "Flex-cut spring arms",
            CaseSectionDiagram::LeafSpring,
        ),
    ]
    .into_iter()
    .filter(|(style, ..)| {
        EnclosureArchitecture::gasket_style_supported_for_carrier(*style, carrier)
    })
    .map(|(style, label, detail, diagram)| VisualChoice::new(style, label, detail, diagram))
    .collect()
}

pub(crate) fn with_gasket_style(
    architecture: &EnclosureArchitecture,
    style: GasketStyle,
) -> EnclosureArchitecture {
    match architecture {
        EnclosureArchitecture::Gasket {
            two_piece,
            carrier,
            plate_mode,
            compression,
            closure,
            ..
        } => {
            let plate_mode =
                if EnclosureArchitecture::gasket_plate_mode_supported(*plate_mode, *carrier, style)
                {
                    *plate_mode
                } else {
                    PlateMode::Plated
                };
            EnclosureArchitecture::Gasket {
                style,
                two_piece: two_piece.clone(),
                carrier: *carrier,
                plate_mode,
                compression: compression.clone(),
                closure: closure.clone(),
            }
        }
        other => other.clone(),
    }
}

pub(crate) fn with_carrier(
    architecture: &EnclosureArchitecture,
    carrier: GasketCarrier,
) -> EnclosureArchitecture {
    match architecture {
        EnclosureArchitecture::Gasket {
            style,
            two_piece,
            plate_mode,
            compression,
            closure,
            ..
        } => {
            let style =
                if EnclosureArchitecture::gasket_style_supported_for_carrier(*style, carrier) {
                    *style
                } else {
                    GasketStyle::PoronStrip
                };
            let plate_mode = if EnclosureArchitecture::gasket_plate_mode_supported(
                *plate_mode,
                carrier,
                style,
            ) {
                *plate_mode
            } else {
                PlateMode::Plated
            };
            EnclosureArchitecture::Gasket {
                style,
                carrier,
                two_piece: two_piece.clone(),
                plate_mode,
                compression: compression.clone(),
                closure: closure.clone(),
            }
        }
        other => other.clone(),
    }
}

pub(crate) fn with_plate_mode(
    architecture: &EnclosureArchitecture,
    plate_mode: PlateMode,
) -> EnclosureArchitecture {
    match architecture {
        EnclosureArchitecture::Gasket {
            style,
            two_piece,
            carrier,
            compression,
            closure,
            ..
        } => EnclosureArchitecture::Gasket {
            style: *style,
            plate_mode,
            two_piece: two_piece.clone(),
            carrier: *carrier,
            compression: compression.clone(),
            closure: closure.clone(),
        },
        other => other.clone(),
    }
}

pub(crate) fn with_closure(
    architecture: &EnclosureArchitecture,
    closure: Option<CaseClosureSpec>,
) -> EnclosureArchitecture {
    match architecture {
        EnclosureArchitecture::Gasket {
            style,
            two_piece,
            carrier,
            plate_mode,
            compression,
            ..
        } => EnclosureArchitecture::Gasket {
            style: *style,
            closure,
            two_piece: two_piece.clone(),
            carrier: *carrier,
            plate_mode: *plate_mode,
            compression: compression.clone(),
        },
        other => other.clone(),
    }
}

pub(crate) fn with_compression(
    architecture: &EnclosureArchitecture,
    compression: Option<GasketCompressionSpec>,
) -> EnclosureArchitecture {
    match architecture {
        EnclosureArchitecture::Gasket {
            style,
            two_piece,
            carrier,
            plate_mode,
            closure,
            ..
        } => EnclosureArchitecture::Gasket {
            style: *style,
            compression,
            two_piece: two_piece.clone(),
            carrier: *carrier,
            plate_mode: *plate_mode,
            closure: closure.clone(),
        },
        other => other.clone(),
    }
}

fn commit_compression(
    send: Sender,
    architecture: EnclosureArchitecture,
    mutate: impl FnOnce(&mut GasketCompressionSpec),
) {
    let EnclosureArchitecture::Gasket { compression, .. } = &architecture else {
        return;
    };
    let mut next = compression.clone().unwrap_or_else(default_compression);
    mutate(&mut next);
    send.send(MechanicalSettingsPatch::SetArchitecture(Some(
        with_compression(&architecture, Some(next)),
    )));
}

fn compression_commit(
    send: Sender,
    architecture: &EnclosureArchitecture,
    mut mutate: impl FnMut(&mut GasketCompressionSpec, f64) + 'static,
) -> impl FnMut(f64) + 'static {
    let architecture = architecture.clone();
    move |value| commit_compression(send, architecture.clone(), |spec| mutate(spec, value))
}

/// Orthogonal gasket editors: carrier, style, plate mode, closure, and the
/// compression/travel stack. Rendered inside the Construction fields so the
/// surrounding fieldset owns editability.
#[component]
pub(crate) fn GasketSection(
    architecture: EnclosureArchitecture,
    send: Sender,
    on_architecture_change: EventHandler<EnclosureArchitecture>,
) -> Element {
    let EnclosureArchitecture::Gasket {
        style,
        carrier,
        plate_mode,
        compression,
        closure,
        ..
    } = &architecture
    else {
        return rsx! {};
    };
    let plateless_allowed =
        EnclosureArchitecture::gasket_plate_mode_supported(PlateMode::Plateless, *carrier, *style);
    let active_closure = closure_kind(closure.as_ref());
    let carrier_choices = vec![
        VisualChoice::new(
            GasketCarrier::Pcb,
            "PCB tabs",
            "Floating-PCB tabs carry the gasket",
            CaseSectionDiagram::CarrierPcb,
        ),
        VisualChoice::new(
            GasketCarrier::Plate,
            "Plate tabs",
            "Switch plate ears carry the gasket",
            CaseSectionDiagram::CarrierPlate,
        ),
    ];
    let plate_mode_choices = vec![
        VisualChoice::new(
            PlateMode::Plated,
            "Plated",
            "Standard switch plate above PCB",
            CaseSectionDiagram::PlateFull,
        ),
        VisualChoice::new(
            PlateMode::Plateless,
            "Plateless",
            "Direct PCB mount without a plate",
            CaseSectionDiagram::Plateless,
        )
        .with_disabled_reason(
            (!plateless_allowed).then_some("Plateless needs PCB tabs or an O-ring gasket."),
        ),
    ];
    let closure_choices = vec![
        VisualChoice::new(
            ClosureKind::Screws,
            "Outboard screws",
            "Screws outboard of the PCB",
            CaseSectionDiagram::ClosureScrews,
        ),
        VisualChoice::new(
            ClosureKind::Magnets,
            "Magnets",
            "Ø3.0 × 2.1 mm, 3.0 mm step",
            CaseSectionDiagram::ClosureMagnets,
        ),
    ];
    rsx! {
        VisualChoiceGrid::<GasketCarrier> {
            label: "Gasket carrier",
            hint: "Which layer carries the perimeter gasket tabs",
            selected: Some(*carrier),
            options: carrier_choices,
            on_select: {
                let architecture = architecture.clone();
                move |next| {
                    on_architecture_change.call(with_carrier(&architecture, next));
                }
            },
        }
        VisualChoiceGrid::<GasketStyle> {
            label: "Gasket style",
            hint: "Isolator profile matched to the active carrier",
            selected: Some(*style),
            options: gasket_style_choices(*carrier),
            on_select: {
                let architecture = architecture.clone();
                move |next| {
                    send.send(MechanicalSettingsPatch::SetArchitecture(Some(
                        with_gasket_style(&architecture, next),
                    )));
                }
            },
        }
        VisualChoiceGrid::<PlateMode> {
            label: "Plate mode",
            hint: "Whether switches sit in a plate or directly in the PCB",
            selected: Some(*plate_mode),
            options: plate_mode_choices,
            on_select: {
                let architecture = architecture.clone();
                move |next| {
                    send.send(MechanicalSettingsPatch::SetArchitecture(Some(
                        with_plate_mode(&architecture, next),
                    )));
                }
            },
        }
        if !plateless_allowed {
            p { class: "od-hint", "Plateless needs PCB tabs or an O-ring gasket." }
        }
        VisualChoiceGrid::<ClosureKind> {
            label: "Case closure",
            hint: "How the top and bottom halves fasten together",
            selected: Some(active_closure),
            options: closure_choices,
            on_select: {
                let architecture = architecture.clone();
                let closure = closure.clone();
                move |next| {
                    send.send(MechanicalSettingsPatch::SetArchitecture(Some(
                        with_closure(
                            &architecture,
                            Some(closure_for_kind(closure.as_ref(), next)),
                        ),
                    )));
                }
            },
        }
        if active_closure == ClosureKind::Magnets {
            KeyValueRow {
                label: "Magnet spec".to_owned(),
                value: "Ø3.0 × 2.1 mm, 3.0 mm step".to_owned(),
            }
        }
        ToggleField {
            label: "Custom compression",
            checked: compression.is_some(),
            on_commit: {
                let architecture = architecture.clone();
                move |enabled: bool| {
                    send.send(MechanicalSettingsPatch::SetArchitecture(Some(
                        with_compression(&architecture, enabled.then(default_compression)),
                    )));
                }
            },
        }
        if let Some(spec) = compression.clone() {
            div { class: "od-field-row",
                NumericField {
                    label: "Free thickness",
                    unit: "mm",
                    value: spec.free_thickness_mm,
                    min: 0.5,
                    max: 6.0,
                    step: 0.1,
                    on_commit: compression_commit(send, &architecture, |spec, v| spec.free_thickness_mm = v),
                }
                NumericField {
                    label: "Preload",
                    unit: "%",
                    value: spec.preload_ratio * 100.0,
                    min: 0.0,
                    max: 45.0,
                    step: 1.0,
                    on_commit: compression_commit(send, &architecture, |spec, v| spec.preload_ratio = v / 100.0),
                }
                NumericField {
                    label: "Downward travel",
                    unit: "mm",
                    value: spec.downward_travel_mm,
                    min: 0.0,
                    max: 2.0,
                    step: 0.05,
                    on_commit: compression_commit(send, &architecture, |spec, v| spec.downward_travel_mm = v),
                }
                NumericField {
                    label: "Upward travel",
                    unit: "mm",
                    value: spec.upward_travel_mm,
                    min: 0.0,
                    max: 2.0,
                    step: 0.05,
                    on_commit: compression_commit(send, &architecture, |spec, v| spec.upward_travel_mm = v),
                }
            }
        }
    }
}
