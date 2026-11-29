//! Orthogonal gasket controls: carrier, style, plate mode, closure, and the
//! compression/travel stack. Every control commits a whole-struct
//! [`MechanicalSettingsPatch::SetArchitecture`] patch; the pure helpers below
//! keep the untouched axes stable when one axis changes.
use super::{MechanicalSettingsPatch, Sender};
use boardstudio_model::model::{
    CaseClosureSpec, EnclosureArchitecture, GasketCarrier, GasketCompressionSpec, GasketStyle,
    PlateMode,
};
use boardstudio_web_ui_shared::inspector_fields::{NumericField, SelectField, ToggleField};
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
}

/// The closure the compiler builds: only `Magnets` branches to magnetic rails,
/// so an absent or snap closure reads as outboard screws.
pub(crate) fn closure_kind(closure: Option<&CaseClosureSpec>) -> ClosureKind {
    match closure {
        Some(CaseClosureSpec::Magnets { .. }) => ClosureKind::Magnets,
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
        (_, ClosureKind::Screws) => CaseClosureSpec::Screws { hardware_id: None },
        (_, ClosureKind::Magnets) => default_magnets(),
    }
}

pub(crate) fn carrier_options() -> Vec<(GasketCarrier, String)> {
    vec![
        (GasketCarrier::Pcb, "PCB tabs (Floating-PCB)".into()),
        (GasketCarrier::Plate, "Plate tabs".into()),
    ]
}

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

pub(crate) fn closure_options() -> Vec<(ClosureKind, String)> {
    vec![
        (ClosureKind::Screws, "Outboard screws".into()),
        (ClosureKind::Magnets, "Magnets".into()),
    ]
}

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

/// Orthogonal gasket editors: carrier, style, plate mode, closure, and the
/// compression/travel stack. Rendered inside the Construction fields so the
/// surrounding fieldset owns editability.
#[component]
pub(crate) fn GasketSection(architecture: EnclosureArchitecture, send: Sender) -> Element {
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
    rsx! {
        SelectField::<GasketCarrier> {
            label: "Gasket carrier",
            value: *carrier,
            options: carrier_options(),
            on_commit: {
                let architecture = architecture.clone();
                move |next| {
                    send.send(MechanicalSettingsPatch::SetArchitecture(Some(
                        with_carrier(&architecture, next),
                    )));
                }
            },
        }
        SelectField::<GasketStyle> {
            label: "Gasket style",
            value: *style,
            options: gasket_options(*carrier),
            on_commit: {
                let architecture = architecture.clone();
                move |next| {
                    send.send(MechanicalSettingsPatch::SetArchitecture(Some(
                        with_gasket_style(&architecture, next),
                    )));
                }
            },
        }
        SelectField::<PlateMode> {
            label: "Plate mode",
            value: *plate_mode,
            options: plate_mode_options(*carrier, *style),
            on_commit: {
                let architecture = architecture.clone();
                move |next| {
                    send.send(MechanicalSettingsPatch::SetArchitecture(Some(
                        with_plate_mode(&architecture, next),
                    )));
                }
            },
        }
        SelectField::<ClosureKind> {
            label: "Case closure",
            value: closure_kind(closure.as_ref()),
            options: closure_options(),
            on_commit: {
                let architecture = architecture.clone();
                let closure = closure.clone();
                move |next| {
                    send.send(MechanicalSettingsPatch::SetArchitecture(Some(
                        with_closure(&architecture, Some(closure_for_kind(closure.as_ref(), next))),
                    )));
                }
            },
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
            NumericField {
                label: "Free thickness",
                unit: "mm",
                value: spec.free_thickness_mm,
                min: 0.5,
                max: 6.0,
                step: 0.1,
                on_commit: {
                    let architecture = architecture.clone();
                    move |value| {
                        commit_compression(send, architecture.clone(), |spec| {
                            spec.free_thickness_mm = value;
                        });
                    }
                },
            }
            NumericField {
                label: "Preload",
                unit: "%",
                value: spec.preload_ratio * 100.0,
                min: 0.0,
                max: 45.0,
                step: 1.0,
                on_commit: {
                    let architecture = architecture.clone();
                    move |value| {
                        commit_compression(send, architecture.clone(), |spec| {
                            spec.preload_ratio = value / 100.0;
                        });
                    }
                },
            }
            NumericField {
                label: "Downward travel",
                unit: "mm",
                value: spec.downward_travel_mm,
                min: 0.0,
                max: 2.0,
                step: 0.05,
                on_commit: {
                    let architecture = architecture.clone();
                    move |value| {
                        commit_compression(send, architecture.clone(), |spec| {
                            spec.downward_travel_mm = value;
                        });
                    }
                },
            }
            NumericField {
                label: "Upward travel",
                unit: "mm",
                value: spec.upward_travel_mm,
                min: 0.0,
                max: 2.0,
                step: 0.05,
                on_commit: {
                    let architecture = architecture.clone();
                    move |value| {
                        commit_compression(send, architecture.clone(), |spec| {
                            spec.upward_travel_mm = value;
                        });
                    }
                },
            }
        }
    }
}
