//! Case-only geometry for documents without a usable board outline.

use crate::model::*;

pub(super) fn case_contours(
    document: &ProjectDoc,
    accepted: &[BoardContours],
    board_id: &str,
) -> (Vec<Contour>, bool) {
    let declared = accepted
        .iter()
        .find(|entry| entry.board_id == board_id)
        .map(|entry| entry.contours.clone())
        .filter(|contours| contours.iter().any(|contour| !contour.hole))
        .unwrap_or_else(|| recompute_contours(document, board_id));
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

pub(in crate::mechanical) fn fallback_case_contours(
    document: &ProjectDoc,
    board_id: &str,
) -> Vec<Contour> {
    boardstudio_core_kernel::fallback_case_contours(document, board_id).unwrap_or_default()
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

pub(in crate::mechanical) fn wants_wireless_battery(document: &ProjectDoc) -> bool {
    document
        .hardware
        .as_ref()
        .is_some_and(|hardware| hardware.transport == HardwareTransport::Wireless)
}
