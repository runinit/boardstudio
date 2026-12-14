//! Edit-boundary enforcement for `ExteriorProfileSpec::max_height_mm`.
//!
//! # Partial-repair policy for already over-limit designs
//!
//! When an edit targets a board or paired split half:
//! 1. **Compliant before edit** (`before_height <= before_limit + 1e-6`, or no prior limit):
//!    Any edit resulting in `after_height > after_limit + 1e-6` on any affected half
//!    is rejected, reporting the minimum required height and (for split pairs) the
//!    limiting half.
//! 2. **Already over-limit loaded document** (`before_height > before_limit + 1e-6`):
//!    - Imported/loaded over-limit designs remain inspectable and repairable.
//!    - Unrelated edits that do not increase enclosure height beyond
//!      `before_height + 1e-6` and do not tighten `max_height_mm` are permitted.
//!    - Partial repairs that strictly reduce enclosure height (`after_height < before_height - 1e-6`)
//!      or raise/clear `max_height_mm` are permitted even if the resulting height
//!      still exceeds `after_limit`.
//!    - Edits that worsen height (`after_height > before_height + 1e-6`) or tighten
//!      an already-violated cap (`after_limit < before_limit - 1e-6`) are rejected.
//!    - Live battery placement drags still report `ExceedsMaxHeight` as blocked
//!      until the candidate itself satisfies `<= limit + 1e-6`, while non-battery
//!      edits and inspector limit changes follow the partial-repair policy above.

use super::super::inputs::{effective_document_with_contours, effective_inputs_inner};
use crate::model::*;
use boardstudio_model::mechanical::change::{
    MechanicalChange, MechanicalEdit, MechanicalTarget, PairChange,
};

pub(super) fn affected_targets(
    before_doc: Option<&ProjectDoc>,
    after_doc: &ProjectDoc,
    edit: &MechanicalEdit,
) -> Vec<MechanicalTarget> {
    let mut targets = vec![edit.target.clone()];
    let mut add_instance = |id: &str| {
        let candidate = MechanicalTarget::Instance {
            instance_id: id.to_owned(),
        };
        if !targets.contains(&candidate) {
            targets.push(candidate);
        }
    };
    if let MechanicalTarget::Instance { instance_id } = &edit.target {
        for doc in before_doc.into_iter().chain(std::iter::once(after_doc)) {
            if let Some(hardware) = doc.hardware.as_ref() {
                for pair in &hardware.pairs {
                    if pair.members.iter().any(|member| member == instance_id) {
                        for member in &pair.members {
                            add_instance(member);
                        }
                    }
                }
            }
        }
    }
    if let MechanicalChange::Pair(PairChange::Link { members, .. }) = &edit.change {
        for member in members {
            add_instance(member);
        }
    }
    targets
}

pub(super) fn any_target_has_limit(
    doc: &ProjectDoc,
    board_contours: &[BoardContours],
    edit: &MechanicalEdit,
) -> bool {
    affected_targets(None, doc, edit)
        .iter()
        .any(|target| target_max_height_mm(doc, board_contours, target).is_some())
}

fn target_max_height_mm(
    doc: &ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
) -> Option<f64> {
    effective_inputs_inner(doc, board_contours, target, false)
        .ok()?
        .configuration
        .exterior_profile
        .max_height_mm
        .filter(|limit| limit.is_finite() && *limit > 0.0)
}

fn resolved_enclosure_height_mm(
    doc: &ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
) -> Option<f64> {
    let (effective, contours) =
        effective_document_with_contours(doc, target, board_contours).ok()?;
    effective.mechanical.as_ref()?;
    crate::mechanical::resolve::resolve(&effective, &contours).enclosure_height_mm
}

fn target_half_label(doc: &ProjectDoc, target: &MechanicalTarget) -> String {
    match target {
        MechanicalTarget::Board { board_id } => board_id.clone(),
        MechanicalTarget::Instance { instance_id } => doc
            .hardware
            .as_ref()
            .and_then(|hardware| hardware.instances.iter().find(|i| i.id == *instance_id))
            .map(|instance| {
                if instance.name.trim().is_empty() {
                    instance.id.clone()
                } else {
                    instance.name.clone()
                }
            })
            .unwrap_or_else(|| instance_id.clone()),
    }
}

fn format_mm(value: f64, excess: f64) -> String {
    if excess > 0.0 && excess < 0.005 {
        format!("{value:.3} mm")
    } else if excess < 0.05 {
        format!("{value:.2} mm")
    } else {
        format!("{value:.1} mm")
    }
}

struct HeightViolation {
    required_mm: f64,
    limit_mm: f64,
    sort_key: String,
    half_label: String,
}

pub(super) fn enforce(
    before_doc: Option<&ProjectDoc>,
    after_doc: &ProjectDoc,
    board_contours: &[BoardContours],
    edit: &MechanicalEdit,
) -> Result<(), String> {
    let targets = affected_targets(before_doc, after_doc, edit);
    let mut violations: Vec<HeightViolation> = Vec::new();
    for target in &targets {
        let Some(after_limit) = target_max_height_mm(after_doc, board_contours, target) else {
            continue;
        };
        let Some(after_height) = resolved_enclosure_height_mm(after_doc, board_contours, target)
        else {
            continue;
        };
        if after_height <= after_limit + 1e-6 {
            continue;
        }
        let before_over_limit = before_doc.and_then(|b_doc| {
            let b_limit = target_max_height_mm(b_doc, board_contours, target)?;
            let b_height = resolved_enclosure_height_mm(b_doc, board_contours, target)?;
            (b_height > b_limit + 1e-6).then_some((b_limit, b_height))
        });
        if let Some((before_limit, before_height)) = before_over_limit {
            let tightened = after_limit < before_limit - 1e-6;
            let worsened = after_height > before_height + 1e-6;
            if !tightened && !worsened {
                continue;
            }
        }
        let sort_key = match target {
            MechanicalTarget::Board { board_id } => board_id.clone(),
            MechanicalTarget::Instance { instance_id } => instance_id.clone(),
        };
        violations.push(HeightViolation {
            required_mm: after_height,
            limit_mm: after_limit,
            sort_key,
            half_label: target_half_label(after_doc, target),
        });
    }
    let Some(worst) = violations.into_iter().max_by(|a, b| {
        a.required_mm
            .total_cmp(&b.required_mm)
            .then_with(|| b.sort_key.cmp(&a.sort_key))
    }) else {
        return Ok(());
    };
    let excess = (worst.required_mm - worst.limit_mm).max(0.0);
    let required_text = format_mm(worst.required_mm, excess);
    let limit_text = format_mm(worst.limit_mm, excess);
    if targets.len() > 1 || matches!(edit.target, MechanicalTarget::Instance { .. }) {
        Err(format!(
            "{} enclosure height requires at least {required_text} (exceeds maximum height limit of {limit_text}).",
            worst.half_label
        ))
    } else {
        Err(format!(
            "Enclosure height requires at least {required_text} (exceeds maximum height limit of {limit_text})."
        ))
    }
}
