//! Applies one typed mechanical edit against the accepted document.
//!
//! Defaults, validation, linked-feature propagation and closure-clearance
//! projection live here, behind the mechanical module's seam. The Case adapter
//! submits a typed [`MechanicalEdit`] and the operation reports only the durable
//! ids whose values or memberships actually changed.
//!
//! One accepted edit owns its whole result: the effective configuration change,
//! absent closure-mount initialization and the generated closure-clearance
//! projection. Every mutation is staged on a clone, so a failure (including a
//! missing required mounting-hole template) leaves the accepted document untouched,
//! and the complete result is one Undo step. A change equal to the accepted value
//! that needs no initialization is a no-op that reports nothing.
use crate::model::*;

use super::inputs::effective_inputs_inner;
use boardstudio_model::mechanical::change::{MechanicalChange, MechanicalEdit, MechanicalTarget};

mod changes;
mod closures;
mod feature_lifecycle;
mod identity;
mod ownership;
mod processes;
mod projection;
mod types;
mod validation;

pub use crate::mechanical::types::resolve_target;
pub use changes::{affects_outline, default_configuration, requires_projection};
use closures::apply_settings;
use feature_lifecycle::apply_feature_lifecycle;
pub use feature_lifecycle::{install_feature, remove_feature};
pub use identity::{IdentityFloor, MechanicalIdentityLedger};
pub use ownership::reconcile_physical_topology;
use ownership::{
    disable, enable, initialize_closures, link_mirror_pair, remove_physical_instance,
    unlink_mirror_pair,
};
use projection::target_board_id;
pub use types::MechanicalEditDisposition;

/// Applies one mechanical edit, returning the changed durable ids.
///
/// The configuration owner (the canonical board id or the physical instance id)
/// is always the first reported id; profile, hardware, critical-fit, opening,
/// mount and process ids follow when the ported code changes them, then the
/// generated clearance part ids, definition ids and membership owners the
/// projection actually changed.
pub fn apply(
    doc: &mut ProjectDoc,
    board_contours: &[BoardContours],
    edit: &MechanicalEdit,
) -> Result<Vec<String>, String> {
    apply_with_ledger(
        doc,
        board_contours,
        edit,
        &MechanicalIdentityLedger::default(),
    )
}

/// Applies one mechanical edit with the owning Core session's identity high-water
/// marks. The public [`apply`] path supplies an empty ledger for standalone callers.
pub fn apply_with_ledger(
    doc: &mut ProjectDoc,
    board_contours: &[BoardContours],
    edit: &MechanicalEdit,
    identities: &MechanicalIdentityLedger,
) -> Result<Vec<String>, String> {
    // Stage the whole edit on a clone so any later failure leaves the accepted
    // document - configuration, initialization and projection - untouched.
    let mut next = doc.clone();
    let changed = apply_staged(&mut next, board_contours, edit, identities)?;
    *doc = next;
    Ok(changed)
}

/// Evaluates one typed mechanical edit against the accepted document.
///
/// This is the read-only half of the operation: it shares the private apply and
/// evaluation implementation with [`apply`], so a resolver no-op is detected by
/// the same rules the commit uses, and it never exposes a prepared replacement
/// document. A missing or ineligible target is [`MechanicalEditDisposition::Retire`]
/// (the queued intent is dropped silently); structural problems - malformed values
/// or a missing or invalid mounting-hole template - are `Err` with no mutation.
/// `board_contours` is the accepted board outline projection: absent closure
/// mounts are proposed from it (never from a fresh recompute of the proposed
/// document), and contour-dependent projection and fit findings resolve against it.
pub fn evaluate_edit(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    edit: &MechanicalEdit,
) -> Result<MechanicalEditDisposition, String> {
    // A target that no longer exists retires: the queued intent was authored
    // against an entity that has since been removed, so it must be dropped rather
    // than redirected at whatever now occupies its place.
    if !target_exists(document, &edit.target) {
        return Ok(MechanicalEditDisposition::Retire);
    }
    // Pending settings and feature edits retire when their construction is
    // disabled or otherwise unavailable. Explicit lifecycle edits still apply.
    if !matches!(
        edit.change,
        MechanicalChange::Enable | MechanicalChange::Disable
    ) {
        let Ok(inputs) = effective_inputs_inner(document, board_contours, &edit.target, false)
        else {
            return Ok(MechanicalEditDisposition::Retire);
        };
        // A queued edit must never be redirected at whatever later addition reused the identity.
        if addressed_entity_is_gone(&inputs.configuration, &edit.change) {
            return Ok(MechanicalEditDisposition::Retire);
        }
    }
    let mut next = document.clone();
    match apply_staged(
        &mut next,
        board_contours,
        edit,
        &MechanicalIdentityLedger::default(),
    ) {
        Ok(changed) if changed.is_empty() => Ok(MechanicalEditDisposition::Unchanged),
        Ok(_) => Ok(MechanicalEditDisposition::Changed),
        Err(message) => Err(message),
    }
}

/// Whether the change addresses an opening/vertex identity that no longer exists.
///
fn addressed_entity_is_gone(
    configuration: &MechanicalConfiguration,
    change: &MechanicalChange,
) -> bool {
    let opening = |id: &str| {
        configuration
            .openings
            .as_ref()
            .is_some_and(|openings| openings.iter().any(|entry| entry.id == id))
    };
    let vertex = |opening_id: &str, vertex_id: &str| {
        configuration
            .openings
            .as_ref()
            .and_then(|openings| openings.iter().find(|entry| entry.id == opening_id))
            .is_some_and(|entry| entry.vertices.iter().any(|v| v.id == vertex_id))
    };
    match change {
        MechanicalChange::RemoveOpening { opening_id }
        | MechanicalChange::AddOpeningVertex { opening_id } => !opening(opening_id),
        MechanicalChange::RemoveOpeningVertex {
            opening_id,
            vertex_id,
        } => !opening(opening_id) || !vertex(opening_id, vertex_id),
        MechanicalChange::SetOpeningDimension {
            opening_id,
            vertex_id,
            ..
        } => {
            !opening(opening_id)
                || vertex_id
                    .as_deref()
                    .is_some_and(|vertex_id| !vertex(opening_id, vertex_id))
        }
        _ => false,
    }
}

/// Whether the edit target still exists in the accepted document.
fn target_exists(document: &ProjectDoc, target: &MechanicalTarget) -> bool {
    match target {
        MechanicalTarget::Board { board_id } => {
            document.boards.iter().any(|board| board.id == *board_id)
        }
        MechanicalTarget::Instance { instance_id } => {
            document.hardware.as_ref().is_some_and(|hardware| {
                hardware
                    .instances
                    .iter()
                    .any(|instance| instance.id == *instance_id)
            })
        }
    }
}

fn apply_staged(
    doc: &mut ProjectDoc,
    board_contours: &[BoardContours],
    edit: &MechanicalEdit,
    identities: &MechanicalIdentityLedger,
) -> Result<Vec<String>, String> {
    let board_id = target_board_id(doc, &edit.target)?;
    match &edit.change {
        MechanicalChange::Enable => enable(doc, board_contours, &edit.target, &board_id, edit),
        MechanicalChange::Disable => disable(doc, &edit.target, &board_id, edit),
        MechanicalChange::InitializeClosures => {
            initialize_closures(doc, board_contours, &edit.target, &board_id, edit)
        }
        MechanicalChange::LinkMirrorPair { .. } => link_mirror_pair(doc, &board_id, edit),
        MechanicalChange::UnlinkMirrorPair { .. } => unlink_mirror_pair(doc, &board_id, edit),
        MechanicalChange::RemovePhysicalInstance => {
            remove_physical_instance(doc, board_contours, edit)
        }
        MechanicalChange::MakeFeatureLocal { .. }
        | MechanicalChange::OmitFeatureMember { .. }
        | MechanicalChange::RejoinFeatureMember { .. } => apply_feature_lifecycle(doc, edit),
        change => apply_settings(doc, board_contours, edit, change, &board_id, identities),
    }
}

#[cfg(test)]
use feature_lifecycle::find_feature_value;
#[cfg(test)]
use identity::merge_identity_floor;
#[cfg(test)]
use processes::initial_switch_family;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod battery_tests;

#[cfg(test)]
mod identity_merge_tests;
