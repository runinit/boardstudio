//! Orthogonal gasket controls: carrier, style, plate mode, closure, and the
//! compression/travel stack. Every control commits a whole-struct
//! [`MechanicalSettingsPatch::SetArchitecture`] patch; the pure helpers below
//! keep the untouched axes stable when one axis changes.
use super::visual_cards::{CaseSectionDiagram, VisualChoice, VisualChoiceGrid};
use super::{MechanicalSettingsPatch, Sender};
use boardstudio_model::model::{
    CaseClosureSpec, EnclosureArchitecture, GasketCarrier, GasketCompressionSpec, GasketStyle,
    MIN_CLOSURE_STEP_HEIGHT_MM, MIN_GASKET_DOWNWARD_TRAVEL_MM, MagneticRailEndCap,
    MagneticRailProfile, PlateMode, ResolvedMagneticRail, min_magnetic_rail_disc_pitch_mm,
};
use boardstudio_web_ui_shared::inspector_fields::{NumericField, ToggleField};
use boardstudio_web_ui_shared::inspector_primitives::{ChoiceRow, KeyValueRow, SubSection};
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
/// the curated defaults when the kind changes. Switching between the two magnetic
/// closures carries the shared interlocking step lip (step height and radial
/// clearance) and the blind pocket depth, so a tuned lip survives the switch.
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
        (
            Some(CaseClosureSpec::MagneticRails {
                strip_depth_mm,
                step_height_mm,
                radial_clearance_mm,
                ..
            }),
            ClosureKind::Magnets,
        ) => {
            let mut next = default_magnets();
            if let CaseClosureSpec::Magnets {
                depth_mm,
                step_height_mm: step,
                radial_clearance_mm: radial,
                ..
            } = &mut next
            {
                *depth_mm = *strip_depth_mm;
                *step = *step_height_mm;
                *radial = *radial_clearance_mm;
            }
            next
        }
        (
            Some(CaseClosureSpec::Magnets {
                depth_mm,
                step_height_mm,
                radial_clearance_mm,
                ..
            }),
            ClosureKind::MagneticRails,
        ) => {
            let mut next = CaseClosureSpec::default_magnetic_rails();
            if let CaseClosureSpec::MagneticRails {
                strip_depth_mm,
                step_height_mm: step,
                radial_clearance_mm: radial,
                ..
            } = &mut next
            {
                *strip_depth_mm = *depth_mm;
                *step = *step_height_mm;
                *radial = *radial_clearance_mm;
            }
            next
        }
        (_, ClosureKind::Screws) => CaseClosureSpec::Screws { hardware_id: None },
        (_, ClosureKind::Magnets) => default_magnets(),
        (_, ClosureKind::MagneticRails) => CaseClosureSpec::default_magnetic_rails(),
    }
}

/// Model default for `MagneticRailProfile::DiscArray::spacing_mm`.
const DEFAULT_DISC_SPACING_MM: f64 = 6.0;

/// Which continuous rail profile is selected, independent of its tuning.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RailProfileKind {
    Bar,
    DiscArray,
}

pub(crate) fn rail_profile_kind(profile: &MagneticRailProfile) -> RailProfileKind {
    match profile {
        MagneticRailProfile::Bar { .. } => RailProfileKind::Bar,
        MagneticRailProfile::DiscArray { .. } => RailProfileKind::DiscArray,
    }
}

/// Rail closure with `kind` as its profile. Every dimension field is kept; only the
/// profile's own tuning (end cap or disc spacing) starts from its default when the
/// profile kind actually changes.
pub(crate) fn with_rail_profile(
    closure: &CaseClosureSpec,
    kind: RailProfileKind,
) -> CaseClosureSpec {
    let mut next = closure.clone();
    if let CaseClosureSpec::MagneticRails {
        strip_width_mm,
        recess_clearance_mm,
        min_wall_mm,
        profile,
        ..
    } = &mut next
        && rail_profile_kind(profile) != kind
    {
        *profile = match kind {
            RailProfileKind::Bar => MagneticRailProfile::Bar {
                end_cap: MagneticRailEndCap::Auto,
            },
            RailProfileKind::DiscArray => MagneticRailProfile::DiscArray {
                spacing_mm: DEFAULT_DISC_SPACING_MM.max(min_magnetic_rail_disc_pitch_mm(
                    *strip_width_mm,
                    *recess_clearance_mm,
                    *min_wall_mm,
                )),
            },
        };
    }
    next
}

fn clamp_disc_spacing(closure: &mut CaseClosureSpec) {
    if let CaseClosureSpec::MagneticRails {
        strip_width_mm,
        recess_clearance_mm,
        min_wall_mm,
        profile: MagneticRailProfile::DiscArray { spacing_mm },
        ..
    } = closure
    {
        let min_pitch =
            min_magnetic_rail_disc_pitch_mm(*strip_width_mm, *recess_clearance_mm, *min_wall_mm);
        *spacing_mm = (*spacing_mm).max(min_pitch);
    }
}

/// Resolved rail summary, e.g. `2 rails · 84.0 mm · 0 discs`.
pub(crate) fn magnetic_rail_summary(rails: &[ResolvedMagneticRail]) -> String {
    let total_mm = rails.iter().fold(0.0, |total, rail| total + rail.length);
    let discs: usize = rails.iter().map(|rail| rail.disc_centers.len()).sum();
    format!("{} rails · {total_mm:.1} mm · {discs} discs", rails.len())
}

/// Commit `mutate` applied to the active closure spec; a no-op without one.
fn closure_commit<V: 'static>(
    send: Sender,
    architecture: &EnclosureArchitecture,
    mut mutate: impl FnMut(&mut CaseClosureSpec, V) + 'static,
) -> impl FnMut(V) + 'static {
    let architecture = architecture.clone();
    move |value| {
        let EnclosureArchitecture::Gasket {
            closure: Some(closure),
            ..
        } = &architecture
        else {
            return;
        };
        let mut next = closure.clone();
        mutate(&mut next, value);
        send.send(MechanicalSettingsPatch::SetArchitecture(Some(
            with_closure(&architecture, Some(next)),
        )));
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
    .map(|(style, label, detail, diagram)| {
        VisualChoice::new(style, label, detail, diagram).with_aria_label(label)
    })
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
            "Screws",
            "Screws outboard of the PCB",
            CaseSectionDiagram::ClosureScrews,
        )
        .with_aria_label("Screws"),
        VisualChoice::new(
            ClosureKind::Magnets,
            "Magnets",
            "Discrete round magnet pockets",
            CaseSectionDiagram::ClosureMagnets,
        )
        .with_aria_label("Magnets"),
        VisualChoice::new(
            ClosureKind::MagneticRails,
            "Magnetic rails",
            "Continuous rails along straight runs",
            CaseSectionDiagram::ClosureMagneticRails,
        )
        .with_aria_label("Magnetic rails"),
    ];
    // The resolved rail summary reads the accepted assembly from the settings slot
    // (this component is a consumer, never the slot's provider).
    let settings_slot = try_use_context::<super::MechanicalSettingsSlot>();
    let rail_summary = settings_slot
        .filter(|_| active_closure == ClosureKind::MagneticRails)
        .and_then(|slot| slot.current().scene)
        .and_then(|scene| scene.assembly)
        .map(|assembly| magnetic_rail_summary(&assembly.magnetic_rails));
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
        if let Some(spec @ CaseClosureSpec::Magnets { .. }) = closure.clone() {
            MagnetClosureFields { architecture: architecture.clone(), spec, send }
        }
        if let Some(spec @ CaseClosureSpec::MagneticRails { .. }) = closure.clone() {
            MagneticRailFields { architecture: architecture.clone(), spec, summary: rail_summary, send }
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
                    min: MIN_GASKET_DOWNWARD_TRAVEL_MM,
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

/// Live dimensions of discrete round magnet pockets.
#[component]
fn MagnetClosureFields(
    architecture: EnclosureArchitecture,
    spec: CaseClosureSpec,
    send: Sender,
) -> Element {
    let CaseClosureSpec::Magnets {
        diameter_mm,
        depth_mm,
        step_height_mm,
        radial_clearance_mm,
        min_per_half,
    } = spec
    else {
        return rsx! {};
    };
    rsx! {
        SubSection { title: "Magnet pockets".to_owned(),
            div { class: "od-field-row",
                NumericField {
                    label: "Diameter",
                    unit: "mm",
                    value: diameter_mm,
                    min: 1.0,
                    max: 20.0,
                    step: 0.1,
                    on_commit: closure_commit(send, &architecture, |c, v| if let CaseClosureSpec::Magnets { diameter_mm, .. } = c { *diameter_mm = v }),
                }
                NumericField {
                    label: "Depth",
                    unit: "mm",
                    value: depth_mm,
                    min: 0.5,
                    max: 10.0,
                    step: 0.1,
                    on_commit: closure_commit(send, &architecture, |c, v| if let CaseClosureSpec::Magnets { depth_mm, .. } = c { *depth_mm = v }),
                }
                NumericField {
                    label: "Step height",
                    unit: "mm",
                    value: step_height_mm,
                    min: MIN_CLOSURE_STEP_HEIGHT_MM,
                    max: 10.0,
                    step: 0.1,
                    on_commit: closure_commit(send, &architecture, |c, v| if let CaseClosureSpec::Magnets { step_height_mm, .. } = c { *step_height_mm = v }),
                }
                NumericField {
                    label: "Radial clearance",
                    unit: "mm",
                    value: radial_clearance_mm,
                    min: 0.0,
                    max: 1.0,
                    step: 0.05,
                    precision: 2,
                    on_commit: closure_commit(send, &architecture, |c, v| if let CaseClosureSpec::Magnets { radial_clearance_mm, .. } = c { *radial_clearance_mm = v }),
                }
                NumericField {
                    label: "Min / half",
                    value: f64::from(min_per_half),
                    min: 1.0,
                    max: 32.0,
                    step: 1.0,
                    precision: 0,
                    on_commit: closure_commit(send, &architecture, |c, v: f64| if let CaseClosureSpec::Magnets { min_per_half, .. } = c {
                        // The field is bounded to 1..=32, so the rounded value fits.
                        *min_per_half = v.round().clamp(1.0, 32.0) as u32;
                    }),
                }
            }
        }
    }
}

/// Continuous rail profile, recess, lip and resolved summary.
#[component]
fn MagneticRailFields(
    architecture: EnclosureArchitecture,
    spec: CaseClosureSpec,
    summary: Option<String>,
    send: Sender,
) -> Element {
    let CaseClosureSpec::MagneticRails {
        strip_width_mm,
        strip_depth_mm,
        recess_clearance_mm,
        min_wall_mm,
        min_segment_length_mm,
        step_height_mm,
        radial_clearance_mm,
        profile,
    } = spec.clone()
    else {
        return rsx! {};
    };
    let profile_kind = rail_profile_kind(&profile);
    let min_disc_pitch =
        min_magnetic_rail_disc_pitch_mm(strip_width_mm, recess_clearance_mm, min_wall_mm);
    let width_label = match profile_kind {
        RailProfileKind::Bar => "Strip width",
        RailProfileKind::DiscArray => "Disc diameter",
    };
    rsx! {
        SubSection { title: "Magnetic rails".to_owned(),
            ChoiceRow::<RailProfileKind> {
                aria_label: "Rail profile".to_owned(),
                value: profile_kind,
                options: vec![
                    (RailProfileKind::Bar, "Bar strip".to_owned()),
                    (RailProfileKind::DiscArray, "Circular disc array".to_owned()),
                ],
                on_select: {
                    let architecture = architecture.clone();
                    let spec = spec.clone();
                    move |kind| {
                        send.send(MechanicalSettingsPatch::SetArchitecture(Some(with_closure(
                            &architecture,
                            Some(with_rail_profile(&spec, kind)),
                        ))));
                    }
                },
            }
            match profile {
                MagneticRailProfile::Bar { end_cap } => rsx! {
                    ChoiceRow::<MagneticRailEndCap> {
                        aria_label: "End cap".to_owned(),
                        value: end_cap,
                        options: vec![
                            (MagneticRailEndCap::Auto, "Auto".to_owned()),
                            (MagneticRailEndCap::Rounded, "Rounded".to_owned()),
                            (MagneticRailEndCap::Square, "Square".to_owned()),
                        ],
                        on_select: closure_commit(send, &architecture, |c, cap| if let CaseClosureSpec::MagneticRails { profile, .. } = c {
                            *profile = MagneticRailProfile::Bar { end_cap: cap };
                        }),
                    }
                },
                MagneticRailProfile::DiscArray { spacing_mm } => rsx! {
                    NumericField {
                        label: "Disc spacing",
                        unit: "mm",
                        value: spacing_mm,
                        min: min_disc_pitch,
                        max: 50.0_f64.max(min_disc_pitch),
                        step: 0.1,
                        on_commit: closure_commit(send, &architecture, |c, v| {
                            if let CaseClosureSpec::MagneticRails { profile, .. } = c {
                                *profile = MagneticRailProfile::DiscArray { spacing_mm: v };
                                clamp_disc_spacing(c);
                            }
                        }),
                    }
                },
            }
            div { class: "od-field-row",
                NumericField {
                    label: width_label.to_owned(),
                    unit: "mm",
                    value: strip_width_mm,
                    min: 1.0,
                    max: 20.0,
                    step: 0.1,
                    on_commit: closure_commit(send, &architecture, |c, v| {
                        if let CaseClosureSpec::MagneticRails { strip_width_mm, .. } = c {
                            *strip_width_mm = v;
                            clamp_disc_spacing(c);
                        }
                    }),
                }
                NumericField {
                    label: "Recess depth",
                    unit: "mm",
                    value: strip_depth_mm,
                    min: 0.5,
                    max: 10.0,
                    step: 0.1,
                    on_commit: closure_commit(send, &architecture, |c, v| if let CaseClosureSpec::MagneticRails { strip_depth_mm, .. } = c { *strip_depth_mm = v }),
                }
                NumericField {
                    label: "Fit clearance",
                    unit: "mm",
                    value: recess_clearance_mm,
                    min: 0.0,
                    max: 1.0,
                    step: 0.05,
                    precision: 2,
                    on_commit: closure_commit(send, &architecture, |c, v| {
                        if let CaseClosureSpec::MagneticRails { recess_clearance_mm, .. } = c {
                            *recess_clearance_mm = v;
                            clamp_disc_spacing(c);
                        }
                    }),
                }
                NumericField {
                    label: "Step height",
                    unit: "mm",
                    value: step_height_mm,
                    min: MIN_CLOSURE_STEP_HEIGHT_MM,
                    max: 10.0,
                    step: 0.1,
                    on_commit: closure_commit(send, &architecture, |c, v| if let CaseClosureSpec::MagneticRails { step_height_mm, .. } = c { *step_height_mm = v }),
                }
                NumericField {
                    label: "Radial clearance",
                    unit: "mm",
                    value: radial_clearance_mm,
                    min: 0.0,
                    max: 1.0,
                    step: 0.05,
                    precision: 2,
                    on_commit: closure_commit(send, &architecture, |c, v| if let CaseClosureSpec::MagneticRails { radial_clearance_mm, .. } = c { *radial_clearance_mm = v }),
                }
                NumericField {
                    label: "Min wall",
                    unit: "mm",
                    value: min_wall_mm,
                    min: 0.4,
                    max: 5.0,
                    step: 0.1,
                    on_commit: closure_commit(send, &architecture, |c, v| {
                        if let CaseClosureSpec::MagneticRails { min_wall_mm, .. } = c {
                            *min_wall_mm = v;
                            clamp_disc_spacing(c);
                        }
                    }),
                }
                NumericField {
                    label: "Min segment length",
                    unit: "mm",
                    value: min_segment_length_mm,
                    min: 5.0,
                    max: 200.0,
                    step: 1.0,
                    on_commit: closure_commit(send, &architecture, |c, v| if let CaseClosureSpec::MagneticRails { min_segment_length_mm, .. } = c { *min_segment_length_mm = v }),
                }
            }
            if let Some(summary) = summary {
                KeyValueRow { label: "Resolved rails".to_owned(), value: summary }
            }
        }
    }
}

#[cfg(test)]
mod closure_tests {
    use super::*;

    #[test]
    fn switching_magnetic_closures_carries_the_tuned_lip_and_depth() {
        let tuned = CaseClosureSpec::Magnets {
            diameter_mm: 4.0,
            depth_mm: 2.6,
            step_height_mm: 2.4,
            radial_clearance_mm: 0.3,
            min_per_half: 6,
        };
        let CaseClosureSpec::MagneticRails {
            strip_depth_mm,
            step_height_mm,
            radial_clearance_mm,
            ..
        } = closure_for_kind(Some(&tuned), ClosureKind::MagneticRails)
        else {
            panic!("rails");
        };
        assert_eq!(
            (strip_depth_mm, step_height_mm, radial_clearance_mm),
            (2.6, 2.4, 0.3)
        );
        let rails = closure_for_kind(Some(&tuned), ClosureKind::MagneticRails);
        let CaseClosureSpec::Magnets {
            depth_mm,
            step_height_mm,
            radial_clearance_mm,
            ..
        } = closure_for_kind(Some(&rails), ClosureKind::Magnets)
        else {
            panic!("magnets");
        };
        assert_eq!(
            (depth_mm, step_height_mm, radial_clearance_mm),
            (2.6, 2.4, 0.3)
        );
        assert_eq!(
            closure_for_kind(Some(&rails), ClosureKind::MagneticRails),
            rails
        );
    }

    #[test]
    fn toggling_rail_profile_keeps_every_dimension() {
        let mut rails = CaseClosureSpec::default_magnetic_rails();
        if let CaseClosureSpec::MagneticRails { strip_width_mm, .. } = &mut rails {
            *strip_width_mm = 4.5;
        }
        let discs = with_rail_profile(&rails, RailProfileKind::DiscArray);
        let CaseClosureSpec::MagneticRails {
            strip_width_mm,
            profile,
            ..
        } = &discs
        else {
            panic!("rails");
        };
        assert_eq!(*strip_width_mm, 4.5);
        assert_eq!(rail_profile_kind(profile), RailProfileKind::DiscArray);
        assert_eq!(with_rail_profile(&discs, RailProfileKind::DiscArray), discs);
        assert_eq!(with_rail_profile(&discs, RailProfileKind::Bar), rails);
    }

    #[test]
    fn rail_summary_counts_rails_length_and_discs() {
        assert_eq!(magnetic_rail_summary(&[]), "0 rails · 0.0 mm · 0 discs");
    }

    #[test]
    fn disc_array_enforces_minimum_pitch_on_profile_switch_and_dimension_increase() {
        let wide_bar = CaseClosureSpec::MagneticRails {
            strip_width_mm: 6.0,
            strip_depth_mm: 2.1,
            recess_clearance_mm: 0.1,
            min_wall_mm: 1.0,
            min_segment_length_mm: 15.0,
            step_height_mm: 3.0,
            radial_clearance_mm: 0.2,
            profile: MagneticRailProfile::Bar {
                end_cap: MagneticRailEndCap::Auto,
            },
        };
        let min_pitch = min_magnetic_rail_disc_pitch_mm(6.0, 0.1, 1.0);
        assert!((min_pitch - 7.2).abs() < 1e-6);
        let switched = with_rail_profile(&wide_bar, RailProfileKind::DiscArray);
        let CaseClosureSpec::MagneticRails {
            profile: MagneticRailProfile::DiscArray { spacing_mm },
            ..
        } = switched
        else {
            panic!("expected DiscArray");
        };
        assert!(
            spacing_mm >= min_pitch - 1e-6,
            "switched DiscArray spacing {spacing_mm} below min_pitch {min_pitch}"
        );

        let mut widened = switched;
        if let CaseClosureSpec::MagneticRails { strip_width_mm, .. } = &mut widened {
            *strip_width_mm = 8.0;
        }
        clamp_disc_spacing(&mut widened);
        let CaseClosureSpec::MagneticRails {
            profile: MagneticRailProfile::DiscArray { spacing_mm },
            ..
        } = widened
        else {
            panic!("expected DiscArray");
        };
        let widened_min = min_magnetic_rail_disc_pitch_mm(8.0, 0.1, 1.0);
        assert!(
            spacing_mm >= widened_min - 1e-6,
            "clamped DiscArray spacing {spacing_mm} below widened min_pitch {widened_min}"
        );
    }
}
