//! Case-only geometry for documents without a usable board outline.

use crate::geometry2d::{points_bounds, rect_corners};
use crate::matrix::layout::evaluated_part_pose;
use crate::model::*;

pub(super) fn case_contours(
    document: &ProjectDoc,
    accepted: &[BoardContours],
    board_id: &str,
) -> (Vec<Contour>, bool) {
    let declared = match accepted.iter().find(|entry| entry.board_id == board_id) {
        Some(entry) => entry.contours.clone(),
        None => recompute_contours(document, board_id),
    };
    if declared.iter().any(|contour| !contour.hole) {
        return (declared, false);
    }
    let fallback = fallback_case_contours(document, board_id);
    let used_fallback = !fallback.is_empty();
    (fallback, used_fallback)
}

fn recompute_contours(document: &ProjectDoc, board_id: &str) -> Vec<Contour> {
    let projected = boardstudio_core_kernel::outline_edit::resolved_doc(document);
    let (cache, _, _) = crate::geometry::outlines(&projected, None, &[]);
    super::board_contours_for(&projected, &cache, board_id)
}

pub(in crate::mechanical) fn has_declared_case_contours(
    document: &ProjectDoc,
    board_id: &str,
) -> bool {
    recompute_contours(document, board_id)
        .iter()
        .any(|contour| !contour.hole)
}

// Pass XD replaces this temporary bounding outline with the kernel Case envelope.
pub(in crate::mechanical) fn fallback_case_contours(
    document: &ProjectDoc,
    board_id: &str,
) -> Vec<Contour> {
    let Some(board) = document.boards.iter().find(|board| board.id == board_id) else {
        return Vec::new();
    };
    let mut points = Vec::new();
    for part in document
        .parts
        .iter()
        .filter(|part| board.part_ids.contains(&part.id))
    {
        let Some(definition) = document
            .definitions
            .iter()
            .find(|definition| definition.id == part.definition_id)
        else {
            continue;
        };
        if !part.contributes_to_outline(definition) {
            continue;
        }
        let pose = evaluated_part_pose(document, part);
        let courtyard = definition.effective_courtyard(part.keycap);
        points.push(pose.at);
        points.extend(
            courtyard
                .points
                .iter()
                .map(|&point| crate::geometry::part_to_world(point, &pose, part.side.clone())),
        );
        if super::super::is_switch_position(part, definition) {
            // Include the clip opening even when the footprint has only small pads.
            points.extend(
                rect_corners(Vec2 { x: -7.0, y: -7.0 }, Vec2 { x: 7.0, y: 7.0 })
                    .map(|point| crate::geometry::part_to_world(point, &pose, part.side.clone())),
            );
        }
    }
    if points.is_empty()
        || points
            .iter()
            .any(|point| !point.x.is_finite() || !point.y.is_finite())
    {
        return Vec::new();
    }
    let (min, max) = points_bounds(&points);
    let min = Vec2 {
        x: min.x - 4.0,
        y: min.y - 4.0,
    };
    let max = Vec2 {
        x: max.x + 4.0,
        y: max.y + 4.0,
    };
    vec![Contour {
        hole: false,
        points: rect_corners(min, max).to_vec(),
    }]
}

pub(in crate::mechanical) fn fallback_contour_finding(board_id: &str) -> Finding {
    Finding {
        id: "mechanical:temporary-board-outline".into(),
        severity: Severity::Warning,
        scope: Scope::Case,
        message: "Case uses a temporary auto-generated board outline. Review fit after defining the PCB outline.".into(),
        target_ids: vec![board_id.into()],
    }
}

pub(in crate::mechanical) fn battery_omitted_finding(board_id: &str) -> Finding {
    Finding {
        id: "mechanical:auto-battery-omitted".into(),
        severity: Severity::Warning,
        scope: Scope::Case,
        message: "The default wireless battery and cable do not fit inside the board outline. Specify a battery placement to include one.".into(),
        target_ids: vec![board_id.into()],
    }
}

pub(in crate::mechanical) fn wireless_battery(
    document: &ProjectDoc,
    board_id: &str,
    flipped: bool,
) -> Option<MechanicalBattery> {
    let hardware = document.hardware.as_ref()?;
    if hardware.transport != HardwareTransport::Wireless {
        return None;
    }
    let board = document.boards.iter().find(|board| board.id == board_id)?;
    let points: Vec<_> = document
        .parts
        .iter()
        .filter(|part| board.part_ids.contains(&part.id))
        .map(|part| evaluated_part_pose(document, part).at)
        .collect();
    let mut at = Vec2::default();
    if !points.is_empty() {
        let (min, max) = points_bounds(&points);
        at.x = (min.x + max.x) / 2.0 * if flipped { -1.0 } else { 1.0 };
        at.y = (min.y + max.y) / 2.0;
    }
    Some(MechanicalBattery {
        at,
        cable_exit: Vec2 {
            x: at.x + 17.0,
            y: at.y,
        },
        size: Vec3 {
            x: 30.0,
            y: 20.0,
            z: 6.0,
        },
        cable_width: Some(2.0),
    })
}
