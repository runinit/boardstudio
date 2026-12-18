//! Orthogonal gasket controls: carrier, style, plate mode, closure, and the
//! compression/travel stack. Every control commits a whole-struct
//! [`MechanicalSettingsPatch::SetArchitecture`] patch; the pure helpers below
//! keep the untouched axes stable when one axis changes.
use super::shell_joint::ui::ExteriorJointSection;
use super::visual_cards::{
    CaseSectionDiagram, VisualChoice, VisualChoicePicker, visual_choice_label,
};
use super::{Button, ButtonVariant, MechanicalSettingsPatch, Sender, number, number_precision};
use boardstudio_model::model::{
    CaseClosureSpec, EnclosureArchitecture, GasketCarrier, GasketCompressionSpec, GasketStyle,
    MIN_CLOSURE_STEP_HEIGHT_MM, MIN_GASKET_DOWNWARD_TRAVEL_MM, MagneticRailEndCap,
    MagneticRailProfile, PlateMode, ResolvedMagneticRail, min_magnetic_rail_disc_pitch_mm,
};
use boardstudio_web_ui_shared::inspector_primitives::{ChoiceRow, KeyValueRow, SubSection};
use dioxus::prelude::*;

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
/// magnetic closures, so a snap closure reads as outboard screws.
pub(crate) fn closure_kind(closure: &CaseClosureSpec) -> ClosureKind {
    match closure {
        CaseClosureSpec::Magnets { .. } => ClosureKind::Magnets,
        CaseClosureSpec::MagneticRails { .. } => ClosureKind::MagneticRails,
        _ => ClosureKind::Screws,
    }
}

/// Closure spec for `kind`, keeping tuned magnet dimensions, screw hardware, or
/// the curated defaults when the kind changes. Switching between the two magnetic
/// closures carries the shared interlocking step lip (step height and radial
/// clearance) and the blind pocket depth, so a tuned lip survives the switch.
pub(crate) fn closure_for_kind(current: &CaseClosureSpec, kind: ClosureKind) -> CaseClosureSpec {
    match (current, kind) {
        (existing @ CaseClosureSpec::Screws { .. }, ClosureKind::Screws) => existing.clone(),
        (existing @ CaseClosureSpec::Magnets { .. }, ClosureKind::Magnets) => existing.clone(),
        (existing @ CaseClosureSpec::MagneticRails { .. }, ClosureKind::MagneticRails) => {
            existing.clone()
        }
        (
            CaseClosureSpec::MagneticRails {
                strip_depth_mm,
                step_height_mm,
                radial_clearance_mm,
                ..
            },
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
            CaseClosureSpec::Magnets {
                depth_mm,
                step_height_mm,
                radial_clearance_mm,
                ..
            },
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
        (_, ClosureKind::Screws) => CaseClosureSpec::default_screws(),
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
    send.arch_commit(architecture, move |arch, value| {
        if let EnclosureArchitecture::Gasket { closure, .. } = arch {
            mutate(closure, value);
        }
    })
}

/// "Carrier · style" label for the build summary.
pub(crate) fn gasket_summary(carrier: GasketCarrier, style: GasketStyle) -> String {
    let carrier = match carrier {
        GasketCarrier::Pcb => "PCB tabs",
        GasketCarrier::Plate => "Plate tabs",
    };
    let style = visual_choice_label(&GASKET_STYLES, &style).unwrap_or("Gasket");
    format!("{carrier} · {style}")
}

const GASKET_STYLES: [VisualChoice<GasketStyle>; 5] = [
    VisualChoice::new(
        GasketStyle::PoronStrip,
        "Poron strip",
        "Foam strip on top & bottom",
        CaseSectionDiagram::GasketPoron,
    ),
    VisualChoice::new(
        GasketStyle::GasketSock,
        "Gasket sock",
        "Silicone sleeve over tabs",
        CaseSectionDiagram::GasketSock,
    ),
    VisualChoice::new(
        GasketStyle::Tadpole,
        "Tadpole",
        "Silicone pin through plate",
        CaseSectionDiagram::Tadpole,
    ),
    VisualChoice::new(
        GasketStyle::ORing,
        "O-ring",
        "Perimeter silicone ring",
        CaseSectionDiagram::ORing,
    ),
    VisualChoice::new(
        GasketStyle::LeafSpring,
        "Leaf spring",
        "Flex-cut spring arms",
        CaseSectionDiagram::LeafSpring,
    ),
];

fn gasket_style_choices(carrier: GasketCarrier) -> Vec<VisualChoice<GasketStyle>> {
    GASKET_STYLES
        .iter()
        .filter(|choice| {
            EnclosureArchitecture::gasket_style_supported_for_carrier(choice.value, carrier)
        })
        .cloned()
        .collect()
}

pub(crate) fn with_gasket_style(
    architecture: &EnclosureArchitecture,
    style: GasketStyle,
) -> EnclosureArchitecture {
    let mut next = architecture.clone();
    if let EnclosureArchitecture::Gasket {
        style: current_style,
        carrier,
        plate_mode,
        ..
    } = &mut next
    {
        *current_style = style;
        if !EnclosureArchitecture::gasket_plate_mode_supported(*plate_mode, *carrier, style) {
            *plate_mode = PlateMode::Plated;
        }
    }
    next
}

pub(crate) fn with_carrier(
    architecture: &EnclosureArchitecture,
    carrier: GasketCarrier,
) -> EnclosureArchitecture {
    let mut next = architecture.clone();
    if let EnclosureArchitecture::Gasket {
        style,
        carrier: current_carrier,
        plate_mode,
        ..
    } = &mut next
    {
        *current_carrier = carrier;
        if !EnclosureArchitecture::gasket_style_supported_for_carrier(*style, carrier) {
            *style = GasketStyle::PoronStrip;
        }
        if !EnclosureArchitecture::gasket_plate_mode_supported(*plate_mode, carrier, *style) {
            *plate_mode = PlateMode::Plated;
        }
    }
    next
}

fn compression_commit(
    send: Sender,
    architecture: &EnclosureArchitecture,
    mut mutate: impl FnMut(&mut GasketCompressionSpec, f64) + 'static,
) -> impl FnMut(f64) + 'static {
    send.arch_commit(architecture, move |arch, value| {
        if let EnclosureArchitecture::Gasket { compression, .. } = arch {
            mutate(compression, value);
        }
    })
}

/// Orthogonal gasket editors: carrier, style, closure, and the
/// compression/travel stack. Plate mode is owned by the Construction "Plate
/// design" axis. Rendered inside the Construction fields so the surrounding
/// fieldset owns editability.
#[component]
pub(crate) fn GasketSection(
    architecture: EnclosureArchitecture,
    send: Sender,
    on_architecture_change: EventHandler<EnclosureArchitecture>,
) -> Element {
    let EnclosureArchitecture::Gasket {
        style,
        carrier,
        compression,
        closure,
        ..
    } = &architecture
    else {
        return rsx! {};
    };
    let active_closure = closure_kind(closure);
    // Hoisted out of `rsx!`: struct patterns with `{ .. }` inside `if let`
    // confuse the template parser, so match in plain Rust first.
    let magnet_spec = match closure {
        spec @ CaseClosureSpec::Magnets { .. } => Some(spec.clone()),
        _ => None,
    };
    let rail_spec = match closure {
        spec @ CaseClosureSpec::MagneticRails { .. } => Some(spec.clone()),
        _ => None,
    };
    let compression_spec = compression.clone();
    let reset_compression = send.arch_commit(&architecture, |arch, _| {
        if let EnclosureArchitecture::Gasket { compression, .. } = arch {
            *compression = GasketCompressionSpec::poron_default();
        }
    });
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
    let closure_choices = vec![
        VisualChoice::new(
            ClosureKind::Screws,
            "Screws",
            "Screws outboard of the PCB",
            CaseSectionDiagram::ClosureScrews,
        ),
        VisualChoice::new(
            ClosureKind::Magnets,
            "Magnets",
            "Discrete round magnet pockets",
            CaseSectionDiagram::ClosureMagnets,
        ),
        VisualChoice::new(
            ClosureKind::MagneticRails,
            "Magnetic rails",
            "Continuous rails along straight runs",
            CaseSectionDiagram::ClosureMagneticRails,
        ),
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
        VisualChoicePicker::<GasketCarrier> {
            label: "Gasket carrier",
            selected: Some(*carrier),
            options: carrier_choices,
            on_select: {
                let architecture = architecture.clone();
                move |next| {
                    on_architecture_change.call(with_carrier(&architecture, next));
                }
            },
        }
        VisualChoicePicker::<GasketStyle> {
            label: "Gasket style",
            selected: Some(*style),
            options: gasket_style_choices(*carrier),
            on_select: {
                let architecture = architecture.clone();
                move |next| {
                    send.send(MechanicalSettingsPatch::SetArchitecture(
                        with_gasket_style(&architecture, next),
                    ));
                }
            },
        }
        VisualChoicePicker::<ClosureKind> {
            label: "Case closure",
            selected: Some(active_closure),
            options: closure_choices,
            on_select: closure_commit(send, &architecture, |closure, next| {
                *closure = closure_for_kind(closure, next);
            }),
        }
        if let Some(spec) = magnet_spec {
            MagnetClosureFields { architecture: architecture.clone(), spec, send }
        }
        if let Some(spec) = rail_spec {
            MagneticRailFields { architecture: architecture.clone(), spec, summary: rail_summary, send }
        }
        Button {
            variant: ButtonVariant::Secondary,
            onclick: reset_compression,
            "Reset compression to default"
        }
        div { class: "od-field-row",
            {number("Free thickness", "mm", (0.5, Some(6.0), 0.1), compression_spec.free_thickness_mm, compression_commit(send, &architecture, |spec, v| spec.free_thickness_mm = v))}
            {number("Preload", "%", (0.0, Some(45.0), 1.0), compression_spec.preload_ratio * 100.0, compression_commit(send, &architecture, |spec, v| spec.preload_ratio = v / 100.0))}
            {number("Downward travel", "mm", (MIN_GASKET_DOWNWARD_TRAVEL_MM, Some(2.0), 0.05), compression_spec.downward_travel_mm, compression_commit(send, &architecture, |spec, v| spec.downward_travel_mm = v))}
            {number("Upward travel", "mm", (0.0, Some(2.0), 0.05), compression_spec.upward_travel_mm, compression_commit(send, &architecture, |spec, v| spec.upward_travel_mm = v))}
        }
        ExteriorJointSection {
            overlap: super::shell_joint::gasket_two_piece_of(&architecture).and_then(|spec| spec.overlap),
            on_commit: send.arch_commit(&architecture, |arch, next| {
                super::shell_joint::set_gasket_overlap(arch, next);
            }),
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
                {number("Diameter", "mm", (1.0, Some(20.0), 0.1), diameter_mm, closure_commit(send, &architecture, |c, v| if let CaseClosureSpec::Magnets { diameter_mm, .. } = c { *diameter_mm = v }))}
                {number("Depth", "mm", (0.5, Some(10.0), 0.1), depth_mm, closure_commit(send, &architecture, |c, v| if let CaseClosureSpec::Magnets { depth_mm, .. } = c { *depth_mm = v }))}
                {number("Step height", "mm", (MIN_CLOSURE_STEP_HEIGHT_MM, Some(10.0), 0.1), step_height_mm, closure_commit(send, &architecture, |c, v| if let CaseClosureSpec::Magnets { step_height_mm, .. } = c { *step_height_mm = v }))}
                {number_precision("Radial clearance", Some("mm"), (0.0, Some(1.0), 0.05), 2, radial_clearance_mm, closure_commit(send, &architecture, |c, v| if let CaseClosureSpec::Magnets { radial_clearance_mm, .. } = c { *radial_clearance_mm = v }))}
                // The field is bounded to 1..=32, so the rounded value fits.
                {number_precision("Min / half", None, (1.0, Some(32.0), 1.0), 0, f64::from(min_per_half), closure_commit(send, &architecture, |c, v: f64| if let CaseClosureSpec::Magnets { min_per_half, .. } = c { *min_per_half = v.round().clamp(1.0, 32.0) as u32; }))}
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
    } = spec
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
                on_select: closure_commit(send, &architecture, |closure, kind| {
                    *closure = with_rail_profile(closure, kind);
                }),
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
                    {number("Disc spacing", "mm", (min_disc_pitch, Some(50.0_f64.max(min_disc_pitch)), 0.1), spacing_mm, closure_commit(send, &architecture, |c, v| {
                        if let CaseClosureSpec::MagneticRails { profile, .. } = c {
                            *profile = MagneticRailProfile::DiscArray { spacing_mm: v };
                            clamp_disc_spacing(c);
                        }
                    }))}
                },
            }
            div { class: "od-field-row",
                {number(width_label, "mm", (1.0, Some(20.0), 0.1), strip_width_mm, closure_commit(send, &architecture, |c, v| {
                    if let CaseClosureSpec::MagneticRails { strip_width_mm, .. } = c {
                        *strip_width_mm = v;
                        clamp_disc_spacing(c);
                    }
                }))}
                {number("Recess depth", "mm", (0.5, Some(10.0), 0.1), strip_depth_mm, closure_commit(send, &architecture, |c, v| if let CaseClosureSpec::MagneticRails { strip_depth_mm, .. } = c { *strip_depth_mm = v }))}
                {number_precision("Fit clearance", Some("mm"), (0.0, Some(1.0), 0.05), 2, recess_clearance_mm, closure_commit(send, &architecture, |c, v| {
                    if let CaseClosureSpec::MagneticRails { recess_clearance_mm, .. } = c {
                        *recess_clearance_mm = v;
                        clamp_disc_spacing(c);
                    }
                }))}
                {number("Step height", "mm", (MIN_CLOSURE_STEP_HEIGHT_MM, Some(10.0), 0.1), step_height_mm, closure_commit(send, &architecture, |c, v| if let CaseClosureSpec::MagneticRails { step_height_mm, .. } = c { *step_height_mm = v }))}
                {number_precision("Radial clearance", Some("mm"), (0.0, Some(1.0), 0.05), 2, radial_clearance_mm, closure_commit(send, &architecture, |c, v| if let CaseClosureSpec::MagneticRails { radial_clearance_mm, .. } = c { *radial_clearance_mm = v }))}
                {number("Min wall", "mm", (0.4, Some(5.0), 0.1), min_wall_mm, closure_commit(send, &architecture, |c, v| {
                    if let CaseClosureSpec::MagneticRails { min_wall_mm, .. } = c {
                        *min_wall_mm = v;
                        clamp_disc_spacing(c);
                    }
                }))}
                {number("Min segment length", "mm", (5.0, Some(200.0), 1.0), min_segment_length_mm, closure_commit(send, &architecture, |c, v| if let CaseClosureSpec::MagneticRails { min_segment_length_mm, .. } = c { *min_segment_length_mm = v }))}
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
        } = closure_for_kind(&tuned, ClosureKind::MagneticRails)
        else {
            panic!("rails");
        };
        assert_eq!(
            (strip_depth_mm, step_height_mm, radial_clearance_mm),
            (2.6, 2.4, 0.3)
        );
        let rails = closure_for_kind(&tuned, ClosureKind::MagneticRails);
        let CaseClosureSpec::Magnets {
            depth_mm,
            step_height_mm,
            radial_clearance_mm,
            ..
        } = closure_for_kind(&rails, ClosureKind::Magnets)
        else {
            panic!("magnets");
        };
        assert_eq!(
            (depth_mm, step_height_mm, radial_clearance_mm),
            (2.6, 2.4, 0.3)
        );
        assert_eq!(closure_for_kind(&rails, ClosureKind::MagneticRails), rails);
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

#[cfg(test)]
mod commit_tests {
    use super::*;
    #[cfg(not(target_arch = "wasm32"))]
    use crate::test_support::capture_sender;

    #[test]
    fn pcb_gasket_styles_exclude_plate_only_styles() {
        let styles: Vec<GasketStyle> = gasket_style_choices(GasketCarrier::Pcb)
            .into_iter()
            .map(|choice| choice.value)
            .collect();
        assert!(!styles.contains(&GasketStyle::Tadpole));
        assert!(!styles.contains(&GasketStyle::LeafSpring));
        assert!(styles.contains(&GasketStyle::PoronStrip));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn compression_commits_keep_the_untouched_axes_stable() {
        let arch = crate::test_support::gasket_architecture(
            GasketStyle::PoronStrip,
            GasketCarrier::Plate,
            PlateMode::Plated,
            CaseClosureSpec::default_screws(),
        );
        let (dom, send, mut request) = capture_sender();
        let edited = dom.in_runtime(|| {
            let mut commit = compression_commit(send, &arch, |spec, v| spec.free_thickness_mm = v);
            commit(3.0);
            request.write().take().expect("one request").edit
        });
        let MechanicalSettingsPatch::SetArchitecture(EnclosureArchitecture::Gasket {
            style,
            carrier,
            plate_mode,
            compression,
            closure,
            ..
        }) = edited
        else {
            panic!("compression commit keeps the gasket kind");
        };
        assert_eq!(compression.free_thickness_mm, 3.0);
        assert_eq!(
            (style, carrier, plate_mode),
            (
                GasketStyle::PoronStrip,
                GasketCarrier::Plate,
                PlateMode::Plated
            )
        );
        assert_eq!(closure, CaseClosureSpec::default_screws());
    }
}
