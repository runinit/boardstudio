//! Socket standoff and vertical stacking controls for mountable parts.
//!
//! One card per eligible board part (controllers, displays and other
//! top-interface parts): a socket selector (library default, legacy presets,
//! custom height, paired PCB/pin assemblies) with conditional height and pin
//! fields, a `Stacked on` parent selector with a stack-clearance field, and the
//! resolved mount summary (seating height, per-group populations, total pins,
//! under-MCU corridor, USB-C center Z). Every control commits a
//! [`MechanicalSettingsPatch::PartMounting`] patch (`SetSocket` or
//! `SetStackedOn`); the pure helpers below project rows and translate selector
//! values so the components stay free of branching logic.
use boardstudio_core_mechanical::mechanical::part_mounting_candidates;
use boardstudio_core_mechanical_base::mechanical::part_mount;
use boardstudio_model::model::{
    McuPinPreset, MechanicalConfiguration, Part, PartDefinition, PartStackSpec, PcbSocketPreset,
    ProjectDoc, SocketConstruction, SocketKind, SocketRequirement,
};

/// One mountable board part with its accepted socket and stacking values plus
/// the resolved mount summary (Wave 3G display data, projected once).
#[derive(Clone, PartialEq)]
pub(crate) struct PartMountingRow {
    pub(crate) is_controller: bool,
    pub(crate) part_id: String,
    pub(crate) label: String,
    pub(crate) socket: Option<SocketKind>,
    pub(crate) stacked_on: Option<PartStackSpec>,
    pub(crate) definition_default: Option<SocketKind>,
    pub(crate) summary: MountSummary,
}

/// One populated socket contact group, in footprint order.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MountGroupSummary {
    pub(crate) id: String,
    pub(crate) populated: usize,
    pub(crate) requirement: SocketRequirement,
    pub(crate) construction: SocketConstruction,
}

/// Usable space between socket strips: plan spans plus the seating-to-support height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MountCorridor {
    pub(crate) width_mm: f64,
    pub(crate) depth_mm: f64,
    pub(crate) height_mm: f64,
}

/// Resolved display data for one mountable part. Pose-free inputs only; board
/// positions stay in Core. `error` carries a resolve failure while the
/// card's selectors keep editing the accepted values.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MountSummary {
    pub(crate) socket: SocketKind,
    pub(crate) standoff_mm: f64,
    pub(crate) board_offset_mm: f64,
    pub(crate) seating_plane_z: f64,
    pub(crate) groups: Vec<MountGroupSummary>,
    pub(crate) total_populated_pins: usize,
    pub(crate) corridor: Option<MountCorridor>,
    pub(crate) usb_center_z: Option<f64>,
    pub(crate) usb_interface_id: Option<String>,
    pub(crate) swept_usb_span_z: Option<(f64, f64)>,
    /// Top Z of the mounted controller envelope (Sandwich fit input).
    pub(crate) controller_top_z: Option<f64>,
    pub(crate) error: Option<String>,
}

impl MountSummary {
    pub(crate) fn unresolved(socket: SocketKind, error: String) -> Self {
        let standoff_mm = socket.standoff_height_mm();
        Self {
            socket,
            standoff_mm,
            board_offset_mm: standoff_mm,
            seating_plane_z: standoff_mm,
            groups: Vec::new(),
            total_populated_pins: 0,
            corridor: None,
            usb_center_z: None,
            usb_interface_id: None,
            swept_usb_span_z: None,
            controller_top_z: None,
            error: Some(error),
        }
    }
}

/// Eligible board parts sorted deterministically by reference, then id, with
/// resolved mount summaries for the accepted configuration.
pub(crate) fn part_mounting_rows(
    document: &ProjectDoc,
    board_id: &str,
    config: &MechanicalConfiguration,
) -> Vec<PartMountingRow> {
    let mut candidates: Vec<_> = part_mounting_candidates(document, board_id).collect();
    candidates.sort_by(|a, b| a.0.reference.cmp(&b.0.reference).then(a.0.id.cmp(&b.0.id)));
    candidates
        .into_iter()
        .map(|(part, definition)| PartMountingRow {
            is_controller: definition.kind == boardstudio_model::model::PartKind::Controller,
            part_id: part.id.clone(),
            label: format!("{} · {}", part.reference, definition.name),
            socket: part.socket_kind(),
            stacked_on: part.stacked_on(),
            definition_default: definition.socket_kind(),
            summary: summarize_mount(document, board_id, part, definition, config),
        })
        .collect()
}

/// Resolves one part's mount through Core's unified resolver at its evaluated
/// pose, then derives the swept USB span with the same helpers and inputs as
/// the port compiler (`ports.rs`: effective cable spec, fit pad, gasket
/// travel, seating plane base).
pub(crate) fn summarize_mount(
    document: &ProjectDoc,
    board_id: &str,
    part: &Part,
    definition: &PartDefinition,
    config: &MechanicalConfiguration,
) -> MountSummary {
    use boardstudio_core_kernel::matrix::layout::evaluated_part;
    let evaluated = evaluated_part(document, part);
    let definitions: std::collections::HashMap<&str, &PartDefinition> = document
        .definitions
        .iter()
        .map(|definition| (definition.id.as_str(), definition))
        .collect();
    let mount = match part_mount::resolve_part_mount_typed(
        document,
        board_id,
        &evaluated,
        definition,
        &definitions,
        config.pcb_thickness,
    ) {
        Ok(mount) => mount,
        Err(error) => {
            let socket = part_mount_fallback_socket(part, definition);
            return MountSummary::unresolved(socket, error.message().to_owned());
        }
    };
    let groups: Vec<MountGroupSummary> = mount
        .groups()
        .iter()
        .map(|group| MountGroupSummary {
            id: group.id.clone(),
            populated: group.positions_footprint.len(),
            requirement: group.requirement,
            construction: group.construction,
        })
        .collect();
    let total_populated_pins = groups.iter().map(|group| group.populated).sum();
    let corridor = part_mount::under_mcu_corridor(&mount, &evaluated).and_then(|found| {
        corridor_spans(&found.polygon_footprint).map(|(width_mm, depth_mm)| MountCorridor {
            width_mm,
            depth_mm,
            height_mm: found.height_mm,
        })
    });
    let usb_interface_id = mount.usb_interface_id().map(str::to_owned);
    let swept_usb_span_z = usb_interface_id
        .as_deref()
        .and_then(|id| find_port_interface(part, definition, id))
        .and_then(|interface| {
            swept_usb_span(config, &mount, definition, &interface)
                .map(|(_, bottom, top)| (bottom, top))
        });
    // Top-mounted controllers rise above the seating plane; bottom-mounted
    // ones hang below their support face, which caps their top.
    let bottom_mounted = mount.mounting_face()
        == boardstudio_core_mechanical_base::mechanical::keepouts::Band::PcbBottom;
    let controller_top_z = mount.controller_height_mm().map(|height| {
        if bottom_mounted {
            mount.support_face_z()
        } else {
            mount.seating_plane_z() + height
        }
    });
    MountSummary {
        socket: mount.socket(),
        standoff_mm: mount.standoff_mm(),
        board_offset_mm: mount.board_offset_mm(),
        seating_plane_z: mount.seating_plane_z(),
        groups,
        total_populated_pins,
        corridor,
        usb_center_z: mount.usb_center_z(),
        usb_interface_id,
        swept_usb_span_z,
        controller_top_z,
        error: None,
    }
}

/// Best-effort socket for a failed resolve so the card still names the
/// accepted hardware: part override, else library default, else direct.
fn part_mount_fallback_socket(part: &Part, definition: &PartDefinition) -> SocketKind {
    part.socket_kind()
        .or_else(|| definition.socket_kind())
        .unwrap_or(SocketKind::Direct)
}

/// Plan spans of a footprint polygon: `None` for degenerate input.
fn corridor_spans(polygon: &[boardstudio_model::model::Vec2]) -> Option<(f64, f64)> {
    let (mut min_x, mut min_y) = (f64::INFINITY, f64::INFINITY);
    let (mut max_x, mut max_y) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for at in polygon {
        if !at.x.is_finite() || !at.y.is_finite() {
            return None;
        }
        min_x = min_x.min(at.x);
        min_y = min_y.min(at.y);
        max_x = max_x.max(at.x);
        max_y = max_y.max(at.y);
    }
    (max_x > min_x && max_y > min_y).then_some((max_x - min_x, max_y - min_y))
}

/// Merged port interfaces for one placement: authored definition list wins,
/// else the generator registry fallback (mirrors `part_mount`'s merge).
fn find_port_interface(
    part: &Part,
    definition: &PartDefinition,
    id: &str,
) -> Option<boardstudio_model::model::PortInterface> {
    use boardstudio_core_mechanical_base::mechanical::ports::registry_port_interfaces;
    if !definition.port_interfaces.is_empty() {
        return definition
            .port_interfaces
            .iter()
            .find(|interface| interface.id == id)
            .cloned();
    }
    registry_port_interfaces(part, definition)
        .into_iter()
        .find(|interface| interface.id == id)
}

/// Swept USB aperture `(width, bottom, top)` in world Z via the shared sweep,
/// with the compiler's exact inputs (mount seating base, mounting face side).
fn swept_usb_span(
    config: &MechanicalConfiguration,
    mount: &part_mount::ResolvedPartMount,
    definition: &PartDefinition,
    interface: &boardstudio_model::model::PortInterface,
) -> Option<(f64, f64, f64)> {
    use boardstudio_core_mechanical_base::mechanical::datums::port_vertical_travel;
    use boardstudio_core_mechanical_base::mechanical::keepouts::Band;
    use boardstudio_core_mechanical_base::mechanical::ports::access::{
        effective_cable_access, fit_pad, swept_aperture,
    };
    let cable = effective_cable_access(interface, definition);
    let travel = port_vertical_travel(config, false);
    let pad = fit_pad(config.clearance, travel);
    Some(swept_aperture(
        interface.width,
        interface.z_bottom,
        interface.height,
        cable,
        pad,
        travel,
        mount.mounting_face() == Band::PcbBottom,
        mount.seating_plane_z(),
    ))
}

/// Socket selector value: inherit the library default, legacy presets,
/// custom heights, and paired PCB/pin assemblies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SocketKindChoice {
    Inherit,
    Direct,
    MillMaxLow,
    PinHeader,
    Custom,
    AssemblyMillMax315,
    AssemblyLowProfile45,
    AssemblyFemaleHeader,
    AssemblyCustom,
}

/// Conditional field drafts carried alongside the selector so switching
/// choices never jumps the resolved height or drops the pin preset.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SocketDraft {
    pub(crate) height_mm: f64,
    pub(crate) pin: McuPinPreset,
    pub(crate) housing_mm: f64,
    pub(crate) datum_mm: f64,
}

impl SocketDraft {
    fn seed(socket: SocketKind) -> Self {
        let standoff = socket.standoff_height_mm();
        let (pin, housing_mm, datum_mm) = match socket {
            SocketKind::Assembly { pcb, mcu_pin } => (
                mcu_pin,
                part_mount::housing_height_mm(socket),
                pcb.seating_datum_mm(),
            ),
            _ => (McuPinPreset::MachinedRoundPin, 1.8, standoff),
        };
        Self {
            height_mm: standoff,
            pin,
            housing_mm,
            datum_mm,
        }
    }
}

/// Splits an accepted socket into its selector choice and field draft. `None`
/// inherits the library default; explicit `Direct` overrides a socketed
/// library part down to 0 mm without hardware.
pub(crate) fn socket_choice(socket: Option<SocketKind>) -> (SocketKindChoice, SocketDraft) {
    let Some(kind) = socket else {
        return (
            SocketKindChoice::Inherit,
            SocketDraft::seed(SocketKind::Direct),
        );
    };
    let choice = match kind {
        SocketKind::Direct => SocketKindChoice::Direct,
        SocketKind::MillMaxLow => SocketKindChoice::MillMaxLow,
        SocketKind::PinHeader => SocketKindChoice::PinHeader,
        SocketKind::Custom { .. } => SocketKindChoice::Custom,
        SocketKind::Assembly { pcb, .. } => match pcb {
            PcbSocketPreset::MillMax315 => SocketKindChoice::AssemblyMillMax315,
            PcbSocketPreset::LowProfile45 => SocketKindChoice::AssemblyLowProfile45,
            PcbSocketPreset::FemaleHeader254 => SocketKindChoice::AssemblyFemaleHeader,
            PcbSocketPreset::Custom { .. } => SocketKindChoice::AssemblyCustom,
        },
    };
    (choice, SocketDraft::seed(kind))
}

/// Translates a socket selector commit back to the stored value. `Inherit`
/// clears the part override; every other choice stores explicitly (including
/// `Direct`, which overrides a socketed library default).
pub(crate) fn socket_patch(choice: SocketKindChoice, draft: SocketDraft) -> Option<SocketKind> {
    match choice {
        SocketKindChoice::Inherit => None,
        SocketKindChoice::Direct => Some(SocketKind::Direct),
        SocketKindChoice::MillMaxLow => Some(SocketKind::MillMaxLow),
        SocketKindChoice::PinHeader => Some(SocketKind::PinHeader),
        SocketKindChoice::Custom => Some(SocketKind::Custom {
            height_mm: draft.height_mm,
        }),
        SocketKindChoice::AssemblyMillMax315 => Some(SocketKind::Assembly {
            pcb: PcbSocketPreset::MillMax315,
            mcu_pin: draft.pin,
        }),
        SocketKindChoice::AssemblyLowProfile45 => Some(SocketKind::Assembly {
            pcb: PcbSocketPreset::LowProfile45,
            mcu_pin: draft.pin,
        }),
        SocketKindChoice::AssemblyFemaleHeader => Some(SocketKind::Assembly {
            pcb: PcbSocketPreset::FemaleHeader254,
            mcu_pin: draft.pin,
        }),
        SocketKindChoice::AssemblyCustom => Some(SocketKind::Assembly {
            pcb: PcbSocketPreset::Custom {
                housing_height_mm: draft.housing_mm,
                seating_datum_mm: draft.datum_mm,
            },
            mcu_pin: draft.pin,
        }),
    }
}

/// Whether the choice carries a paired assembly (shows the mating-pin selector).
pub(crate) fn socket_choice_is_assembly(choice: SocketKindChoice) -> bool {
    matches!(
        choice,
        SocketKindChoice::AssemblyMillMax315
            | SocketKindChoice::AssemblyLowProfile45
            | SocketKindChoice::AssemblyFemaleHeader
            | SocketKindChoice::AssemblyCustom
    )
}

/// One-line socket name with its seating height for default hints.
pub(crate) fn socket_short_label(socket: SocketKind) -> String {
    let height = socket.standoff_height_mm();
    match socket {
        SocketKind::Direct => "Direct (0 mm)".to_owned(),
        SocketKind::MillMaxLow => "Mill-Max low (2.5 mm)".to_owned(),
        SocketKind::PinHeader => "Pin header (5.0 mm)".to_owned(),
        SocketKind::Custom { .. } => format!("Custom ({height:.1} mm)"),
        SocketKind::Assembly { pcb, .. } => match pcb {
            PcbSocketPreset::MillMax315 => "Mill-Max 315 (2.41 mm)".to_owned(),
            PcbSocketPreset::LowProfile45 => "4.5 mm machined (4.5 mm)".to_owned(),
            PcbSocketPreset::FemaleHeader254 => "Female header (5.0 mm)".to_owned(),
            PcbSocketPreset::Custom { .. } => format!("Custom assembly ({height:.1} mm)"),
        },
    }
}

/// `Stacked on` selector options: the PCB surface plus every other eligible
/// part on the board. The empty id selects the surface.
pub(crate) fn stack_parent_options(
    rows: &[PartMountingRow],
    part_id: &str,
) -> Vec<(String, String)> {
    let mut options = vec![(String::new(), "PCB surface".to_owned())];
    options.extend(
        rows.iter()
            .filter(|row| row.part_id != part_id)
            .map(|row| (row.part_id.clone(), row.label.clone())),
    );
    options
}

/// Translates a stack-parent selector commit back to the stored spec. The
/// surface clears the property; otherwise the accepted clearance carries over.
pub(crate) fn stack_patch(parent_id: &str, clearance_z_mm: f64) -> Option<PartStackSpec> {
    (!parent_id.is_empty()).then(|| PartStackSpec {
        parent_part_id: parent_id.to_owned(),
        clearance_z_mm,
    })
}

pub(crate) mod ui {
    use super::{
        MountSummary, PartMountingRow, SocketDraft, SocketKindChoice, socket_choice,
        socket_choice_is_assembly, socket_patch, socket_short_label, stack_parent_options,
        stack_patch,
    };
    use crate::mechanical_settings::{MechanicalSettingsPatch, Sender};
    use boardstudio_core_mechanical::mechanical::change::PartMountingChange;
    use boardstudio_model::model::{McuPinPreset, SocketKind, SocketRequirement};
    use boardstudio_web_ui_shared::inspector_fields::{NumericField, SelectField};
    use boardstudio_web_ui_shared::inspector_primitives::{ItemCard, KeyValueRow, SubSection};
    use boardstudio_web_ui_shared::ui::callout::{Callout, CalloutVariant};
    use dioxus::prelude::*;
    use std::rc::Rc;

    fn socket_options(default: Option<SocketKind>) -> Vec<(SocketKindChoice, String)> {
        let inherit = match default {
            Some(socket) => format!("Library default · {}", socket_short_label(socket)),
            None => "Library default · direct".to_owned(),
        };
        vec![
            (SocketKindChoice::Inherit, inherit),
            (SocketKindChoice::Direct, "Direct solder (0 mm)".to_owned()),
            (
                SocketKindChoice::MillMaxLow,
                "Mill-Max low-profile, legacy (2.5 mm)".to_owned(),
            ),
            (
                SocketKindChoice::PinHeader,
                "Pin header, legacy (5.0 mm)".to_owned(),
            ),
            (SocketKindChoice::Custom, "Custom height".to_owned()),
            (
                SocketKindChoice::AssemblyMillMax315,
                "Mill-Max 315 + pins (2.41 mm)".to_owned(),
            ),
            (
                SocketKindChoice::AssemblyLowProfile45,
                "4.5 mm machined + pins".to_owned(),
            ),
            (
                SocketKindChoice::AssemblyFemaleHeader,
                "Female header + pins (5.0 mm)".to_owned(),
            ),
            (
                SocketKindChoice::AssemblyCustom,
                "Custom assembly".to_owned(),
            ),
        ]
    }

    fn pin_options() -> Vec<(McuPinPreset, String)> {
        vec![
            (
                McuPinPreset::MachinedRoundPin,
                "Machined round pins".to_owned(),
            ),
            (McuPinPreset::BarePin, "Bare pins".to_owned()),
            (
                McuPinPreset::SquareHeaderPin,
                "Square header + carrier".to_owned(),
            ),
            (McuPinPreset::SpringPin, "Spring pins".to_owned()),
            (McuPinPreset::DirectSolder, "Direct solder".to_owned()),
        ]
    }

    fn group_summary_text(summary: &MountSummary) -> Option<String> {
        (!summary.groups.is_empty()).then(|| {
            summary
                .groups
                .iter()
                .map(|group| {
                    let optional = if group.requirement == SocketRequirement::Optional {
                        " optional"
                    } else {
                        ""
                    };
                    format!("{}: {}{optional}", group.id, group.populated)
                })
                .collect::<Vec<_>>()
                .join(" · ")
        })
    }

    fn corridor_text(summary: &MountSummary) -> String {
        summary.corridor.map_or_else(
            || {
                if summary.standoff_mm > 1e-9 {
                    format!("Open, {:.1} mm (no socket hardware)", summary.standoff_mm)
                } else {
                    "None (direct)".to_owned()
                }
            },
            |corridor| {
                format!(
                    "Bounds {:.1} × {:.1} mm, {:.1} mm tall",
                    corridor.width_mm, corridor.depth_mm, corridor.height_mm
                )
            },
        )
    }

    /// Production MCU mounting cards: socket/pin selectors plus the resolved
    /// seating, population, corridor and USB readouts. Empty boards show the
    /// hint instead of an empty disclosure.
    #[component]
    pub(crate) fn PartMountingSection(rows: Rc<[PartMountingRow]>, send: Sender) -> Element {
        rsx! {
            SubSection {
                title: "MCU mounting".to_owned(),
                badge: (!rows.is_empty()).then(|| rows.len().to_string()),
                finding_key: "mounting".to_owned(),
                if rows.is_empty() {
                    p { class: "od-hint", "Place a controller, display or socketed part to edit its mounting." }
                } else {
                    for row in rows.iter().cloned() {
                        MountCard { key: "{row.part_id}", row: row.clone(), rows: rows.clone(), send }
                    }
                }
            }
        }
    }

    #[component]
    fn MountCard(row: PartMountingRow, rows: Rc<[PartMountingRow]>, send: Sender) -> Element {
        let (choice, draft) = socket_choice(row.socket);
        let stacked_parent = row
            .stacked_on
            .as_ref()
            .map(|stack| stack.parent_part_id.clone())
            .unwrap_or_default();
        let stack_clearance = row
            .stacked_on
            .as_ref()
            .map(|stack| stack.clearance_z_mm)
            .unwrap_or(0.0);
        let stacked = !stacked_parent.is_empty();
        let summary = row.summary.clone();
        rsx! {
            ItemCard { title: row.label.clone(),
                SelectField::<SocketKindChoice> {
                    label: "Socket",
                    value: choice,
                    options: socket_options(row.definition_default),
                    on_commit: {
                        let part_id = row.part_id.clone();
                        move |next: SocketKindChoice| {
                            send.send(MechanicalSettingsPatch::PartMounting(
                                PartMountingChange::SetSocket {
                                    part_id: part_id.clone(),
                                    socket: socket_patch(next, draft),
                                },
                            ));
                        }
                    },
                }
                if choice == SocketKindChoice::Custom {
                    NumericField {
                        label: "Socket height",
                        unit: "mm",
                        value: draft.height_mm,
                        min: 0.0,
                        max: 30.0,
                        step: 0.5,
                        on_commit: {
                            let part_id = row.part_id.clone();
                            move |height: f64| {
                                send.send(MechanicalSettingsPatch::PartMounting(
                                    PartMountingChange::SetSocket {
                                        part_id: part_id.clone(),
                                        socket: socket_patch(
                                            SocketKindChoice::Custom,
                                            SocketDraft { height_mm: height, ..draft },
                                        ),
                                    },
                                ));
                            }
                        },
                    }
                }
                if socket_choice_is_assembly(choice) {
                    SelectField::<McuPinPreset> {
                        label: "Mating pins",
                        value: draft.pin,
                        options: pin_options(),
                        on_commit: {
                            let part_id = row.part_id.clone();
                            move |pin: McuPinPreset| {
                                send.send(MechanicalSettingsPatch::PartMounting(
                                    PartMountingChange::SetSocket {
                                        part_id: part_id.clone(),
                                        socket: socket_patch(choice, SocketDraft { pin, ..draft }),
                                    },
                                ));
                            }
                        },
                    }
                }
                if choice == SocketKindChoice::AssemblyCustom {
                    NumericField {
                        label: "Housing height",
                        unit: "mm",
                        value: draft.housing_mm,
                        min: 0.0,
                        max: 30.0,
                        step: 0.1,
                        on_commit: {
                            let part_id = row.part_id.clone();
                            move |housing: f64| {
                                send.send(MechanicalSettingsPatch::PartMounting(
                                    PartMountingChange::SetSocket {
                                        part_id: part_id.clone(),
                                        socket: socket_patch(
                                            SocketKindChoice::AssemblyCustom,
                                            SocketDraft { housing_mm: housing, ..draft },
                                        ),
                                    },
                                ));
                            }
                        },
                    }
                    NumericField {
                        label: "Seating datum",
                        unit: "mm",
                        value: draft.datum_mm,
                        min: 0.0,
                        max: 30.0,
                        step: 0.1,
                        on_commit: {
                            let part_id = row.part_id.clone();
                            move |datum: f64| {
                                send.send(MechanicalSettingsPatch::PartMounting(
                                    PartMountingChange::SetSocket {
                                        part_id: part_id.clone(),
                                        socket: socket_patch(
                                            SocketKindChoice::AssemblyCustom,
                                            SocketDraft { datum_mm: datum, ..draft },
                                        ),
                                    },
                                ));
                            }
                        },
                    }
                }
                KeyValueRow {
                    label: "Seating height".to_owned(),
                    value: format!("{:.2} mm", summary.standoff_mm),
                }
                if (summary.board_offset_mm - summary.standoff_mm).abs() > 1e-9 {
                    KeyValueRow {
                        label: "Stack offset".to_owned(),
                        value: format!("{:.2} mm", summary.board_offset_mm),
                    }
                }
                if let Some(groups) = group_summary_text(&summary) {
                    KeyValueRow { label: "Socket groups".to_owned(), value: groups }
                }
                if summary.total_populated_pins > 0 {
                    KeyValueRow {
                        label: "Populated pins".to_owned(),
                        value: summary.total_populated_pins.to_string(),
                    }
                }
                KeyValueRow {
                    label: "Under-MCU clearance".to_owned(),
                    value: corridor_text(&summary),
                }
                if let Some(center) = summary.usb_center_z {
                    KeyValueRow {
                        label: "USB-C center Z".to_owned(),
                        value: summary.usb_interface_id.clone().map_or_else(
                            || format!("{center:.2} mm"),
                            |id| format!("{center:.2} mm ({id})"),
                        ),
                    }
                }
                if let Some(error) = summary.error.clone() {
                    Callout { variant: CalloutVariant::Warning, "{error}" }
                }
                SelectField::<String> {
                    label: "Stacked on",
                    value: stacked_parent.clone(),
                    options: stack_parent_options(&rows, &row.part_id),
                    on_commit: {
                        let part_id = row.part_id.clone();
                        move |parent: String| {
                            send.send(MechanicalSettingsPatch::PartMounting(
                                PartMountingChange::SetStackedOn {
                                    part_id: part_id.clone(),
                                    stacked_on: stack_patch(&parent, stack_clearance),
                                },
                            ));
                        }
                    },
                }
                if stacked {
                    NumericField {
                        label: "Stack clearance",
                        unit: "mm",
                        value: stack_clearance,
                        min: 0.0,
                        step: 0.1,
                        on_commit: {
                            let part_id = row.part_id.clone();
                            move |clearance: f64| {
                                send.send(MechanicalSettingsPatch::PartMounting(
                                    PartMountingChange::SetStackedOn {
                                        part_id: part_id.clone(),
                                        stacked_on: stack_patch(&stacked_parent, clearance),
                                    },
                                ));
                            }
                        },
                    }
                }
            }
        }
    }
}
