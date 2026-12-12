//! Mechanical lifecycle and mirror-pair ownership: enable, disable, reset, link, unlink and topology repair.

use super::super::features;
use super::super::inputs::{effective_document_with_contours, effective_inputs_inner};
use super::feature_lifecycle::{
    find_feature_value, install_feature, materialize_feature_value, remove_feature,
};
use super::identity::{identity_reservation_of, merge_identity_floor, reserved_identity_floor};
use super::projection::{
    closure_proposals, initialize_target_closures, owner_id, paired_index, project_changed,
    validate_supplied_template,
};
use super::types::{
    instance_configuration_mut, pair_at, pair_index, persist, physical_hardware,
    physical_hardware_mut,
};
use crate::mechanical::profiles::default_configuration;
use crate::model::*;
use boardstudio_model::mechanical::change::{
    MechanicalChange, MechanicalEdit, MechanicalTarget, PairChange,
};

/// Enables a target that has no effective configuration yet.
///
/// The fresh configuration is closure-initialized and projected like any other
/// change, because its `closure_mounts` starts absent.
pub(super) fn enable(
    doc: &mut ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
    board_id: &str,
    edit: &MechanicalEdit,
) -> Result<Vec<String>, String> {
    if matches!(target, MechanicalTarget::Board { .. })
        && doc
            .mechanical
            .as_ref()
            .is_some_and(|configuration| configuration.board_id == board_id)
    {
        return Ok(Vec::new());
    }
    let inputs = effective_inputs_inner(doc, board_contours, target, false);
    if let Ok(inputs) = &inputs
        && (inputs.automatic || matches!(target, MechanicalTarget::Instance { .. }))
    {
        // A paired second half can inherit construction while still needing
        // its own closure list (generator-parameters ticket 06, finding B).
        if inputs.configuration.effective_closure_mounts().is_none()
            && !inputs.configuration.architecture.is_gasket()
        {
            return initialize_closures(doc, board_contours, target, board_id, edit);
        }
        return Ok(Vec::new());
    }

    validate_supplied_template(edit.mounting_hole.as_deref())?;
    let mut changed = vec![owner_id(target, board_id)];
    let mut configuration = match inputs {
        Ok(inputs) => inputs.configuration,
        Err(_) => {
            persist(doc, target, default_configuration(doc, board_id)?)?;
            effective_inputs_inner(doc, board_contours, target, false)?.configuration
        }
    };
    configuration.closure_mounts = Some(initialize_target_closures(
        doc,
        board_contours,
        target,
        &configuration,
        &mut changed,
    )?);
    persist(doc, target, configuration)?;
    project_changed(
        doc,
        board_contours,
        edit.mounting_hole.as_deref(),
        &mut changed,
    )?;
    Ok(changed)
}

/// Disables Auto or clears the target's authored configuration.
///
/// Disabling can remove generated closure geometry, so it is projection-required
/// and must remove the stale generated clearance parts in the same edit.
pub(super) fn disable(
    doc: &mut ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
    board_id: &str,
    edit: &MechanicalEdit,
) -> Result<Vec<String>, String> {
    let (_, instance) = crate::mechanical::types::resolve_target(doc, target)?;
    let already_disabled = match instance {
        Some(instance) => instance.mechanical_disabled && instance.mechanical.is_none(),
        None => {
            if doc
                .mechanical
                .as_ref()
                .is_some_and(|config| config.board_id != board_id)
            {
                return Ok(Vec::new());
            }
            doc.mechanical_disabled && doc.mechanical.is_none()
        }
    };
    if already_disabled {
        return Ok(Vec::new());
    }
    validate_supplied_template(edit.mounting_hole.as_deref())?;
    let mut changed = Vec::new();
    // Disabling a paired half is the explicit "unlink and disable this half": both
    // halves keep the model they showed, the pair goes, and only the selected half
    // loses its mechanical stack. The user label and confirmation belong to the UI.
    let member_pair = match target {
        MechanicalTarget::Instance { instance_id } => pair_index(doc, instance_id),
        MechanicalTarget::Board { .. } => None,
    };
    if let Some(pair_index) = member_pair {
        let (pair_id, members) = dissolve_pair_ownership(doc, board_contours, pair_index)?;
        changed.push(pair_id);
        changed.extend(members);
    }
    match target {
        MechanicalTarget::Board { .. } => {
            doc.mechanical = None;
            doc.mechanical_disabled = true;
        }
        MechanicalTarget::Instance { instance_id } => {
            let hardware = physical_hardware_mut(doc)?;
            let instance = hardware
                .instances
                .iter_mut()
                .find(|instance| instance.id == *instance_id)
                .ok_or("The selected physical instance is unavailable")?;
            // The reservations outlive the removed stack, so re-enabling this half can
            // never hand a removed opening or vertex identity to a later addition.
            reserve_stored_identities(instance);
            instance.mechanical = None;
            instance.mechanical_disabled = true;
        }
    }
    changed.push(owner_id(target, board_id));
    project_changed(
        doc,
        board_contours,
        edit.mounting_hole.as_deref(),
        &mut changed,
    )?;
    Ok(changed)
}

/// Returns the target's authored case settings to automatic defaults in one edit.
///
/// Only the active scope's stored configuration resets. Another board's canonical
/// configuration, sibling halves, a pair's linked features and shared construction,
/// and every PCB/layout part
/// (including auto-placed gasket tabs and part socket properties) stay as they are.
/// An unpaired target resolves in Auto again; a paired half keeps a default local
/// base because pair ownership requires one; a half Auto cannot resolve (no usable
/// outline) keeps an explicit default so its case does not disappear. Generated
/// clearance parts reproject in the same edit, so the whole reset is one Undo step.
pub(super) fn reset_to_defaults(
    doc: &mut ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
    board_id: &str,
    edit: &MechanicalEdit,
) -> Result<Vec<String>, String> {
    validate_supplied_template(edit.mounting_hole.as_deref())?;
    match target {
        MechanicalTarget::Board { .. } => {
            // Another board's stored configuration is not this scope's to reset.
            if !doc
                .mechanical
                .as_ref()
                .is_some_and(|configuration| configuration.board_id == board_id)
            {
                return Ok(Vec::new());
            }
            doc.mechanical = None;
        }
        MechanicalTarget::Instance { instance_id } => {
            let defaults = default_configuration(doc, board_id)?;
            let paired = pair_index(doc, instance_id).is_some();
            let instance = physical_hardware_mut(doc)?
                .instances
                .iter_mut()
                .find(|instance| instance.id == *instance_id)
                .ok_or("The selected physical instance is unavailable")?;
            let stored = instance.mechanical.as_ref();
            if stored.is_none() || paired && stored == Some(&defaults) {
                return Ok(Vec::new());
            }
            // Removed opening and vertex identities stay reserved, exactly as on
            // disable, so a later addition never reuses one.
            reserve_stored_identities(instance);
            if !paired {
                instance.construction_ownership = MechanicalConstructionOwnership::Local;
            }
            instance.mechanical = paired.then(|| defaults.clone());
            if !paired && effective_inputs_inner(doc, board_contours, target, false).is_err() {
                persist(doc, target, defaults)?;
            }
        }
    }
    let mut changed = vec![owner_id(target, board_id)];
    project_changed(
        doc,
        board_contours,
        edit.mounting_hole.as_deref(),
        &mut changed,
    )?;
    Ok(changed)
}

/// Merges the stored stack's identities into the instance's reservations before the
/// stack is removed or reset.
fn reserve_stored_identities(instance: &mut PhysicalBoardInstance) {
    if let Some(configuration) = instance.mechanical.as_ref() {
        let reservation = identity_reservation_of(configuration);
        instance.mechanical_identity_reservation = Some(
            instance
                .mechanical_identity_reservation
                .map_or(reservation, |existing| existing.merged(reservation)),
        );
    }
}

fn has_projected_hole_drift(
    doc: &ProjectDoc,
    board_contours: &[BoardContours],
    board_id: &str,
    target: &MechanicalTarget,
    assembly: &MechanicalAssembly,
) -> bool {
    let flipped = match target {
        MechanicalTarget::Instance { instance_id } => {
            doc.hardware.as_ref().is_some_and(|hardware| {
                hardware
                    .instances
                    .iter()
                    .any(|instance| instance.id == *instance_id && instance.flipped)
            })
        }
        MechanicalTarget::Board { .. } => false,
    };
    crate::mechanical::clearance::has_projected_hole_drift(
        doc,
        board_contours,
        board_id,
        flipped,
        assembly,
    )
}

/// Initializes absent closure mounts from the resolved assembly and projects them.
///
/// An existing collection can be reprojected when its PCB clearance is missing
/// or obsolete. An explicitly empty closure list stays empty.
pub(super) fn initialize_closures(
    doc: &mut ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
    board_id: &str,
    edit: &MechanicalEdit,
) -> Result<Vec<String>, String> {
    let inputs = effective_inputs_inner(doc, board_contours, target, false)?;
    let (effective, contours) = effective_document_with_contours(doc, target, board_contours)?;
    let assembly = crate::mechanical::resolve::resolve(&effective, &contours);
    let needs_closure_init = inputs.configuration.effective_closure_mounts().is_none()
        && !inputs.configuration.architecture.is_gasket();
    let has_hole_drift = has_projected_hole_drift(doc, board_contours, board_id, target, &assembly);
    if !needs_closure_init && !assembly.closure_holes_blocking_fabrication() && !has_hole_drift {
        return Err("The current stack no longer needs mounting-location initialization.".into());
    }
    validate_supplied_template(edit.mounting_hole.as_deref())?;
    let mut changed = vec![owner_id(target, board_id)];
    // A paired half's effective stack carries the pair's linked features. Only its own stored
    // configuration is written back, so those features are not copied into it.
    let mut configuration = match target {
        MechanicalTarget::Instance { instance_id } if paired_index(doc, target).is_some() => {
            instance_configuration_mut(doc, instance_id)?.clone()
        }
        _ => inputs.configuration,
    };
    if configuration.mounts.is_empty() {
        configuration.mounts = assembly.suggested_suspension_mounts;
    }
    if needs_closure_init {
        configuration.closure_mounts = Some(if paired_index(doc, target).is_some() {
            initialize_target_closures(doc, board_contours, target, &configuration, &mut changed)?
        } else if super::super::rules::uses_sheet_bottom(&configuration) {
            Vec::new()
        } else {
            closure_proposals(assembly.suggested_mounts)
        });
    }
    persist(doc, target, configuration)?;
    project_changed(
        doc,
        board_contours,
        edit.mounting_hole.as_deref(),
        &mut changed,
    )?;
    Ok(changed)
}

/// Establishes an explicit mechanical mirror pair between two physical halves.
///
/// Both members must exist and must not already belong to a pair, the mapping must
/// be finite, the construction source must be one of the members and the pair id
/// must be new. The pair takes the construction source's shared subset and one
/// linked feature per reviewed correspondence. Each correspondence chooses its own
/// source half (`source_instance_id`, defaulting to the first member), whose accepted
/// effective geometry becomes the single authored value; the other half derives the
/// exact inverse. Both members become `Pair`-owned; a missing stored configuration
/// is materialized first so pair ownership always has a valid local base for the
/// fields the pair does not own.
pub(super) fn link_mirror_pair(
    doc: &mut ProjectDoc,
    _board_id: &str,
    edit: &MechanicalEdit,
) -> Result<Vec<String>, String> {
    let MechanicalChange::Pair(PairChange::Link {
        pair_id,
        members,
        mapping,
        construction_source,
        correspondences,
    }) = &edit.change
    else {
        return Err("The link operation was dispatched with another change.".into());
    };
    let hardware = physical_hardware(doc)?;
    if hardware.pairs.iter().any(|pair| pair.id == *pair_id) {
        return Err(format!(
            "A mechanical pair named {pair_id:?} already exists."
        ));
    }
    let [first, second] = members;
    if first == second {
        return Err("A mechanical pair requires two distinct physical instances.".into());
    }
    for member in members {
        // The members may belong to different boards: one reversible PCB used twice
        // and distinct left/right PCB designs are both supported explicit pairs. The
        // map is supplied, never inferred from names, coordinates or flip flags.
        if !hardware.instances.iter().any(|entry| entry.id == *member) {
            return Err(format!("Physical instance {member:?} is unavailable."));
        }
        if hardware
            .pairs
            .iter()
            .any(|pair| pair.members.iter().any(|candidate| candidate == member))
        {
            return Err(format!(
                "Physical instance {member:?} already belongs to a mechanical pair."
            ));
        }
    }
    if !mapping.at.x.is_finite() || !mapping.at.y.is_finite() || !mapping.rotation.is_finite() {
        return Err("The mechanical pair mapping must be finite.".into());
    }
    if !members.contains(construction_source) {
        return Err(format!(
            "The construction source {construction_source:?} is not a pair member."
        ));
    }

    // Resolve both halves before anything mutates: their effective
    // configurations give the source's shared construction and each half's
    // local features.
    let effective = |instance_id: &String| {
        let target = MechanicalTarget::Instance {
            instance_id: instance_id.clone(),
        };
        effective_inputs_inner(doc, &[], &target, false).map(|inputs| inputs.configuration)
    };
    let configurations = [effective(first)?, effective(second)?];
    let source_index = usize::from(construction_source != first);
    let construction = features::pair_construction(&configurations[source_index]);

    let mut pair = MechanicalMirrorPair {
        id: pair_id.clone(),
        members: members.clone(),
        mapping: *mapping,
        construction,
        construction_source: construction_source.clone(),
        halves: None,
        features: Vec::new(),
    };
    for correspondence in correspondences {
        // Each reviewed match chooses its own source half; absent choice keeps the
        // legacy first-member source. Its accepted effective geometry is read before
        // anything mutates and becomes the pair's single authored value.
        let source_id = correspondence
            .source_instance_id
            .as_deref()
            .unwrap_or(first.as_str());
        let source_index = members
            .iter()
            .position(|member| member == source_id)
            .ok_or_else(|| {
                format!(
                    "The reviewed source {source_id:?} is not a source member of the mechanical pair."
                )
            })?;
        let (source_feature_id, other_feature_id) = if source_index == 0 {
            (
                &correspondence.first_feature_id,
                &correspondence.second_feature_id,
            )
        } else {
            (
                &correspondence.second_feature_id,
                &correspondence.first_feature_id,
            )
        };
        let value = find_feature_value(
            &configurations[source_index],
            correspondence.kind,
            source_feature_id,
        )
        .ok_or_else(|| {
            format!(
                "Physical instance {source_id:?} has no {:?} feature {source_feature_id:?}.",
                correspondence.kind
            )
        })?;
        if find_feature_value(
            &configurations[1 - source_index],
            correspondence.kind,
            other_feature_id,
        )
        .is_none()
        {
            return Err(format!(
                "Physical instance {:?} has no {:?} feature {other_feature_id:?}.",
                members[1 - source_index],
                correspondence.kind
            ));
        }
        features::add_linked_feature(
            &mut pair,
            MechanicalFeature {
                id: correspondence.first_feature_id.clone(),
                kind: correspondence.kind,
                author: source_id.to_string(),
                value,
                members: Vec::new(),
            },
        )?;
    }

    let hardware = physical_hardware_mut(doc)?;
    for (index, member) in members.iter().enumerate() {
        let instance = hardware
            .instances
            .iter_mut()
            .find(|entry| entry.id == *member)
            .ok_or("Physical instance is unavailable")?;
        instance.construction_ownership = MechanicalConstructionOwnership::Pair;
        let configuration = instance
            .mechanical
            .get_or_insert_with(|| configurations[index].clone());
        // Each reviewed correspondence is now one linked feature, so neither half
        // keeps a local copy of it.
        for correspondence in correspondences {
            let feature_id = if index == 0 {
                &correspondence.first_feature_id
            } else {
                &correspondence.second_feature_id
            };
            remove_feature(configuration, correspondence.kind, feature_id);
        }
    }
    hardware.pairs.push(pair);
    // The document's own rules decide whether the reviewed link is consistent.
    features::validate(doc)?;

    let mut changed = vec![pair_id.clone(), members[0].clone(), members[1].clone()];
    project_changed(doc, &[], edit.mounting_hole.as_deref(), &mut changed)?;
    Ok(changed)
}

/// Removes one physical half from its pair, preserving the survivor's visible model.
///
/// The target must name the removed half. The survivor's accepted effective model -
/// its pair-derived geometry, shared construction and hardware-specific values - is
/// materialized into its own configuration first, so nothing it showed is lost, and
/// then the pair is cleared and the member removed with its references. Generated
/// closure holes and memberships refresh in the same atomic edit.
pub(super) fn remove_physical_instance(
    doc: &mut ProjectDoc,
    board_contours: &[BoardContours],
    edit: &MechanicalEdit,
) -> Result<Vec<String>, String> {
    let MechanicalTarget::Instance { instance_id } = &edit.target else {
        return Err(
            "Removing a physical instance needs a physical-instance target; a board target is malformed."
                .into(),
        );
    };
    validate_supplied_template(edit.mounting_hole.as_deref())?;
    let (pair_index, survivor_id) = pair_membership(doc, instance_id)?;
    // The survivor's visible model is read from the accepted state before the pair is
    // cleared, so materializing it cannot lose pair-derived geometry or construction.
    let survivor = materialize_pair_member(doc, board_contours, &survivor_id)?
        .ok_or("The surviving physical instance has no effective mechanical configuration.")?;
    let pair_id = pair_at(doc, pair_index)?.id.clone();
    physical_hardware_mut(doc)?.pairs.remove(pair_index);
    localize_member(doc, &survivor_id, Some(survivor))?;
    physical_hardware_mut(doc)?
        .instances
        .retain(|instance| instance.id != *instance_id);
    if doc.physical_instance_id.as_deref() == Some(instance_id.as_str()) {
        doc.physical_instance_id = None;
    }
    let mut changed = vec![pair_id, survivor_id, instance_id.clone()];
    project_changed(
        doc,
        board_contours,
        edit.mounting_hole.as_deref(),
        &mut changed,
    )?;
    Ok(changed)
}

/// The pair that owns `instance_id`, as its index and the other member's id.
pub(super) fn pair_membership(
    doc: &ProjectDoc,
    instance_id: &str,
) -> Result<(usize, String), String> {
    let hardware = physical_hardware(doc)?;
    let Some(index) = hardware
        .pairs
        .iter()
        .position(|pair| pair.members.iter().any(|member| member == instance_id))
    else {
        return Err(format!(
            "Physical instance {instance_id:?} is not part of a mechanical pair."
        ));
    };
    let survivor = hardware.pairs[index]
        .members
        .iter()
        .find(|member| *member != instance_id)
        .cloned()
        .ok_or("The mechanical pair has no other member.")?;
    Ok((index, survivor))
}

/// Repairs mechanical pair ownership after a wholesale topology replacement.
///
/// A replacement document can add or remove physical instances without going through
/// the typed pair operations. Any pair whose member is gone is dropped, and its
/// survivor keeps the model it showed before the replacement by materializing that
/// accepted effective configuration locally. An instance still marked pair-owned
/// without a pair becomes local, so a topology change can never leave dangling
/// ownership or lose visible geometry. The remaining pairs are validated.
pub fn reconcile_physical_topology(
    doc: &mut ProjectDoc,
    before: &ProjectDoc,
) -> Result<Vec<String>, String> {
    let Some(hardware) = doc.hardware.as_ref() else {
        return Ok(Vec::new());
    };
    let live: std::collections::BTreeSet<String> = hardware
        .instances
        .iter()
        .map(|instance| instance.id.clone())
        .collect();
    let dangling: Vec<usize> = hardware
        .pairs
        .iter()
        .enumerate()
        .filter(|(_, pair)| {
            pair.members
                .iter()
                .any(|member| !live.contains(member.as_str()))
        })
        .map(|(index, _)| index)
        .collect();
    let mut changed = Vec::new();
    for index in dangling.into_iter().rev() {
        let pair = pair_at(doc, index)?.clone();
        doc.hardware
            .as_mut()
            .ok_or("Physical instances are unavailable")?
            .pairs
            .remove(index);
        changed.push(pair.id.clone());
        let survivor = pair
            .members
            .iter()
            .find(|member| live.contains(member.as_str()))
            .cloned();
        if let Some(survivor_id) = survivor {
            let configuration = materialize_pair_member(before, &[], &survivor_id)?;
            localize_member(doc, &survivor_id, configuration)?;
            changed.push(survivor_id);
        }
    }
    let hardware = physical_hardware_mut(doc)?;
    let paired: std::collections::BTreeSet<String> = hardware
        .pairs
        .iter()
        .flat_map(|pair| pair.members.iter().cloned())
        .collect();
    let orphans: Vec<String> = hardware
        .instances
        .iter()
        .filter(|instance| {
            instance.construction_ownership == MechanicalConstructionOwnership::Pair
                && !paired.contains(&instance.id)
        })
        .map(|instance| instance.id.clone())
        .collect();
    for instance_id in orphans {
        let configuration = materialize_pair_member(before, &[], &instance_id)?;
        localize_member(doc, &instance_id, configuration)?;
        changed.push(instance_id);
    }
    // A replacement must not introduce an inconsistent pair either.
    features::validate(doc)?;
    Ok(changed)
}

/// Materializes destination-local magnetic rail anchors for linked pair rails
/// whose author is the other half before pair ownership ends.
fn materialize_pair_rails(
    doc: &ProjectDoc,
    board_contours: &[BoardContours],
    pair: &MechanicalMirrorPair,
    instance_id: &str,
    configuration: &mut MechanicalConfiguration,
) -> Result<(), String> {
    for feature in &pair.features {
        if feature.kind != MechanicalFeatureKind::MagneticRail || feature.author == instance_id {
            continue;
        }
        let Some(member) = feature.members.iter().find(|member| {
            member.instance_id == instance_id && member.state == MechanicalFeatureState::Linked
        }) else {
            continue;
        };
        if let Some(value) =
            materialize_feature_value(doc, board_contours, pair, feature, instance_id)?
        {
            install_feature(configuration, feature.kind, &member.feature_id, &value)?;
        }
    }
    Ok(())
}

/// Reads one pair member's accepted effective model from `source`, so pair ownership
/// can end without losing anything the half shows.
///
/// The effective configuration already carries the half's visible linked geometry,
/// shared construction and local hardware. Linked magnetic rails authored by the other
/// half are re-anchored on this half's own perimeter, and the identity reservations
/// rise to every identity the pair made visible, so a later addition never reuses one.
/// `None` when the half has no effective configuration. Unlink, Disable, Remove
/// physical instance and topology repair all end pair ownership through this one path.
pub(super) fn materialize_pair_member(
    source: &ProjectDoc,
    board_contours: &[BoardContours],
    instance_id: &str,
) -> Result<Option<MechanicalConfiguration>, String> {
    let target = MechanicalTarget::Instance {
        instance_id: instance_id.to_string(),
    };
    let Ok(inputs) = effective_inputs_inner(source, board_contours, &target, false) else {
        return Ok(None);
    };
    let mut configuration = inputs.configuration;
    if let Some(pair) =
        pair_index(source, instance_id).and_then(|index| pair_at(source, index).ok())
    {
        materialize_pair_rails(
            source,
            board_contours,
            pair,
            instance_id,
            &mut configuration,
        )?;
    }
    merge_identity_floor(&mut configuration, reserved_identity_floor(source, &target))?;
    Ok(Some(configuration))
}

/// Writes a materialized model (when there is one) into the member's own slot and
/// makes the member locally owned, which keeps its shared subset authoritative once
/// the pair is gone. A member the document no longer has is skipped.
fn localize_member(
    doc: &mut ProjectDoc,
    instance_id: &str,
    configuration: Option<MechanicalConfiguration>,
) -> Result<(), String> {
    let Some(instance) = physical_hardware_mut(doc)?
        .instances
        .iter_mut()
        .find(|instance| instance.id == instance_id)
    else {
        return Ok(());
    };
    if configuration.is_some() {
        instance.mechanical = configuration;
    }
    instance.construction_ownership = MechanicalConstructionOwnership::Local;
    Ok(())
}

/// Dissolves the mechanical pair that owns `instance_id`.
///
/// Before the pair is removed each member's effective configuration (including
/// the pair's shared construction) is written to its own slot and every linked
/// feature's visible geometry is materialized, so the halves keep exactly the
/// geometry they showed while paired. Both members become `Local`-owned, which
/// is what keeps their shared subset authoritative after the pair is gone.
pub(super) fn unlink_mirror_pair(
    doc: &mut ProjectDoc,
    board_contours: &[BoardContours],
    _board_id: &str,
    edit: &MechanicalEdit,
) -> Result<Vec<String>, String> {
    let MechanicalChange::Pair(PairChange::Unlink { instance_id }) = &edit.change else {
        return Err("The unlink operation was dispatched with another change.".into());
    };
    let pair_index = pair_index(doc, instance_id).ok_or_else(|| {
        format!("Physical instance {instance_id:?} is not part of a mechanical pair.")
    })?;
    let (pair_id, members) = dissolve_pair_ownership(doc, board_contours, pair_index)?;
    let mut changed = vec![pair_id];
    changed.extend(members);
    project_changed(
        doc,
        board_contours,
        edit.mounting_hole.as_deref(),
        &mut changed,
    )?;
    Ok(changed)
}

/// Materializes both halves' visible models locally and clears their pair.
///
/// Shared by explicit Unlink and by disabling a paired half, so both preserve the
/// geometry, shared construction and hardware-specific settings each half showed while
/// the pair is gone. Returns the pair id and its members.
pub(super) fn dissolve_pair_ownership(
    doc: &mut ProjectDoc,
    board_contours: &[BoardContours],
    pair_index: usize,
) -> Result<(String, Vec<String>), String> {
    let pair = pair_at(doc, pair_index)?.clone();
    // Both halves are read before either changes, so each keeps exactly what it showed.
    let materialized = pair
        .members
        .iter()
        .map(|member| {
            materialize_pair_member(doc, board_contours, member)?.ok_or_else(|| {
                format!("Physical instance {member:?} has no effective mechanical configuration.")
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    for (member, configuration) in pair.members.iter().zip(materialized) {
        localize_member(doc, member, Some(configuration))?;
    }
    physical_hardware_mut(doc)?.pairs.remove(pair_index);
    Ok((pair.id, pair.members.to_vec()))
}
