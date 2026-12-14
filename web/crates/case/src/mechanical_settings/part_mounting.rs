//! Socket standoff and vertical stacking controls for mountable parts.
//!
//! One card per eligible board part (controllers, displays and other
//! top-interface parts): a socket selector with a custom-height field and a
//! `Stacked on` parent selector with a stack-clearance field. Every control
//! commits a [`MechanicalSettingsPatch::PartMounting`] patch (`SetSocket` or
//! `SetStackedOn`); the pure helpers below
//! project rows and translate selector values so the components stay free of
//! branching logic.
use boardstudio_core_mechanical::mechanical::part_mounting_candidates;
use boardstudio_model::model::{PartStackSpec, ProjectDoc, SocketKind};

/// One mountable board part with its accepted socket and stacking values.
#[derive(Clone, PartialEq)]
pub(crate) struct PartMountingRow {
    pub(crate) part_id: String,
    pub(crate) label: String,
    pub(crate) socket: Option<SocketKind>,
    pub(crate) stacked_on: Option<PartStackSpec>,
}

/// Eligible board parts sorted deterministically by reference, then id.
pub(crate) fn part_mounting_rows(document: &ProjectDoc, board_id: &str) -> Vec<PartMountingRow> {
    let mut candidates: Vec<_> = part_mounting_candidates(document, board_id).collect();
    candidates.sort_by(|a, b| a.0.reference.cmp(&b.0.reference).then(a.0.id.cmp(&b.0.id)));
    candidates
        .into_iter()
        .map(|(part, definition)| PartMountingRow {
            part_id: part.id.clone(),
            label: format!("{} · {}", part.reference, definition.name),
            socket: part.socket_kind(),
            stacked_on: part.stacked_on(),
        })
        .collect()
}

/// Socket selector value: the presets plus a custom-height entry.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SocketKindChoice {
    Direct,
    MillMaxLow,
    PinHeader,
    Custom,
}

/// Splits an accepted socket into its selector choice and height draft. An
/// unset socket solders direct; the draft carries the current standoff so
/// switching to `Custom` never jumps the resolved height.
#[cfg(test)]
pub(crate) fn socket_choice(socket: Option<SocketKind>) -> (SocketKindChoice, f64) {
    match socket {
        None | Some(SocketKind::Direct) => (SocketKindChoice::Direct, 0.0),
        Some(SocketKind::MillMaxLow) => (SocketKindChoice::MillMaxLow, 2.5),
        Some(SocketKind::PinHeader) => (SocketKindChoice::PinHeader, 5.0),
        Some(SocketKind::Custom { height_mm }) => (SocketKindChoice::Custom, height_mm),
        // Wave 0: paired assemblies surface as their seating datum height;
        // full preset/pin selectors land with the Case inspector in Wave 3.
        Some(SocketKind::Assembly { pcb, .. }) => {
            (SocketKindChoice::Custom, pcb.seating_datum_mm())
        }
    }
}

/// Translates a socket selector commit back to the stored value. `Direct`
/// clears the property: an unset socket solders direct.
#[cfg(test)]
pub(crate) fn socket_patch(choice: SocketKindChoice, height_mm: f64) -> Option<SocketKind> {
    match choice {
        SocketKindChoice::Direct => None,
        SocketKindChoice::MillMaxLow => Some(SocketKind::MillMaxLow),
        SocketKindChoice::PinHeader => Some(SocketKind::PinHeader),
        SocketKindChoice::Custom => Some(SocketKind::Custom { height_mm }),
    }
}

/// `Stacked on` selector options: the PCB surface plus every other eligible
/// part on the board. The empty id selects the surface.
#[cfg(test)]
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
#[cfg(test)]
pub(crate) fn stack_patch(parent_id: &str, clearance_z_mm: f64) -> Option<PartStackSpec> {
    (!parent_id.is_empty()).then(|| PartStackSpec {
        parent_part_id: parent_id.to_owned(),
        clearance_z_mm,
    })
}
