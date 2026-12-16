//! Closure-mount initialization, generated clearance projection, and target helpers.

use super::super::features;
use super::super::inputs::{effective_document_with_contours, effective_inputs_inner};
use super::super::resolve::resolve;
use super::types::{
    AUTO_CLOSURE_PREFIX, GENERATED_DEFINITION_PREFIX, GENERATED_PART_PREFIX,
    instance_configuration_mut, pair_index, pair_owner_ids, persist,
};
use crate::mechanical::types::resolve_target;
use crate::model::*;
use boardstudio_model::mechanical::change::{MechanicalEdit, MechanicalTarget};

pub(super) fn auto_suspension_mounts(
    doc: &ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
    configuration: &MechanicalConfiguration,
) -> Result<Vec<Mount>, String> {
    if !configuration.mounts.is_empty()
        || configuration.architecture.is_gasket()
        || super::super::rules::uses_sheet_bottom(configuration)
        || super::super::rules::integrated_plate_frame(configuration)
    {
        return Ok(Vec::new());
    }
    let (mut effective, contours) = effective_document_with_contours(doc, target, board_contours)?;
    effective.mechanical = Some(configuration.clone());
    effective.mechanical_auto = true;
    Ok(resolve(&effective, &contours).suggested_suspension_mounts)
}

/// Validates a supplied normalized mounting-hole definition.
///
/// The projection derives its generated footprints from the bundled
/// `ceoloide/mounting_hole_npth` entry, so a definition from another source or one
/// without a drilled pad is rejected before anything mutates.
pub(super) fn validate_mounting_hole(template: &PartDefinition) -> Result<(), String> {
    let source = template
        .generator
        .as_ref()
        .map(|generator| generator.source.as_str());
    if source != Some("ceoloide/mounting_hole_npth") {
        return Err(
            "The mounting-hole definition must be the normalized ceoloide/mounting_hole_npth catalogue entry."
                .into(),
        );
    }
    if !template.pads.iter().any(|pad| pad.drill.is_some()) {
        return Err("The mounting-hole definition has no drilled pad.".into());
    }
    Ok(())
}

/// Rejects a malformed supplied mounting-hole template before anything mutates.
///
/// Settings-only edits validate the template even when the projection never
/// runs, so a malformed catalogue entry is always an error.
pub(super) fn validate_supplied_template(
    mounting_hole: Option<&PartDefinition>,
) -> Result<(), String> {
    if let Some(template) = mounting_hole {
        validate_mounting_hole(template)?;
    }
    Ok(())
}

/// Runs the owned projection and records only the generated ids it changed.
///
/// Generated closure holes and memberships refresh in the same atomic edit, and
/// the reported ids stay deduplicated against the ids the edit already named.
pub(super) fn project_changed(
    doc: &mut ProjectDoc,
    board_contours: &[BoardContours],
    edit: &MechanicalEdit,
    mut changed: Vec<String>,
) -> Result<Vec<String>, String> {
    let mounting_hole = edit.mounting_hole.as_deref();
    validate_supplied_template(mounting_hole)?;
    let projected = crate::mechanical::clearance::project_with_contours(
        doc.clone(),
        board_contours,
        mounting_hole,
    )?;
    changed.extend(generated_change_ids(doc, &projected));
    *doc = projected;
    dedup_changed(&mut changed);
    Ok(changed)
}
/// Resolves the assembly from the proposed document and materializes its
/// suggested closure mounts onto the proposed configuration.
///
/// `doc` must hold the proposed configuration in the target slot so
/// [`effective_document_with_contours`] resolves the same stack the user is
/// configuring. Persisted mounts keep the resolver's dimensions and positions.
fn initialize_closure_mounts(
    doc: &ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
) -> Result<Vec<ClosureMount>, String> {
    let (effective, contours) = effective_document_with_contours(doc, target, board_contours)?;
    let assembly = resolve(&effective, &contours);
    // Only the suggested mounts come from the resolved assembly: the caller's edited
    // configuration is what gets persisted, so initializing cannot drop the field edits
    // the same operation just made (a legacy half's shared field, for example).
    Ok(closure_proposals(assembly.suggested_mounts))
}

pub(super) fn closure_proposals(mut closures: Vec<ClosureMount>) -> Vec<ClosureMount> {
    for closure in &mut closures {
        closure.mount.id = format!("{AUTO_CLOSURE_PREFIX}{}", closure.mount.id);
    }
    closures
}

/// The closure list an initialization stores on the target's own configuration.
///
/// A half outside a pair proposes from its own outline, as before. A paired half never
/// proposes for itself: the pair's closure mounts are proposed once, from its construction
/// source, and linked to the pair (see [`link_pair_closure_proposals`]), so the half stores an
/// empty list of its own. `changed` gains the pair's ids when the pair gains closure mounts.
///
/// Proposals resolve from `configuration`, the edit's proposed stack, as if it were already
/// stored in the target slot; the caller persists it once with the returned list.
pub(super) fn initialize_target_closures(
    doc: &mut ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
    configuration: &MechanicalConfiguration,
    changed: &mut Vec<String>,
) -> Result<Vec<ClosureMount>, String> {
    let mut proposed = doc.clone();
    persist(&mut proposed, target, configuration.clone())?;
    if let Some(pair_index) = paired_index(doc, target) {
        if link_pair_closure_proposals(doc, &proposed, board_contours, pair_index)? {
            changed.extend(pair_owner_ids(doc, pair_index)?);
        }
        return Ok(Vec::new());
    }
    initialize_closure_mounts(&proposed, board_contours, target)
}

/// Proposes a pair's closure mounts once, from its construction source, and links them.
///
/// The construction source is the pair's recorded `constructionSource`. A pair linked before
/// format 5 records none, and its first member is the source. When the source already has a
/// closure list, that list becomes the pair's linked mounts; otherwise the source's own outline
/// proposes them. The source then stores an empty list of its own, so the same mounts are never
/// stored twice. The other half's stored closure list is left as it is: it is hardware that half
/// carries, and linking does not delete it. A pair that already has closure mounts proposes
/// nothing, and neither does a pair whose source is a gasket. Returns whether mounts were linked.
///
/// The proposals read `proposed`, the document with the edit's stack in its target slot; the
/// linked mounts and the source's empty list are written to `doc`.
fn link_pair_closure_proposals(
    doc: &mut ProjectDoc,
    proposed: &ProjectDoc,
    board_contours: &[BoardContours],
    pair_index: usize,
) -> Result<bool, String> {
    let pair = proposed
        .hardware
        .as_ref()
        .and_then(|hardware| hardware.pairs.get(pair_index))
        .ok_or("The mechanical pair is unavailable.")?;
    let source = pair.construction_source.clone();
    let target = MechanicalTarget::Instance {
        instance_id: source.clone(),
    };
    let configuration =
        effective_inputs_inner(proposed, board_contours, &target, false)?.configuration;
    if configuration.architecture.is_gasket() {
        return Ok(false);
    }
    let expected_kind = configuration.architecture.expected_closure_mount_kind();
    let has_active_linked_closure = proposed
        .hardware
        .as_ref()
        .and_then(|hardware| hardware.pairs.get(pair_index))
        .is_some_and(|pair| {
            pair.features.iter().any(|feature| {
                matches!(
                    &feature.value,
                    MechanicalFeatureValue::ClosureMount { closure }
                        if Some(closure.kind) == expected_kind
                ) && feature
                    .members
                    .iter()
                    .any(|member| member.state == MechanicalFeatureState::Linked)
            })
        });
    if has_active_linked_closure {
        return Ok(false);
    }
    let mounts = match configuration.effective_closure_mounts() {
        Some(mounts) => mounts,
        None => initialize_closure_mounts(proposed, board_contours, &target)?,
    };
    let mut pair_taken: std::collections::BTreeSet<String> = proposed
        .hardware
        .as_ref()
        .and_then(|hardware| {
            let pair = hardware.pairs.get(pair_index)?;
            let pair_ids = pair.features.iter().flat_map(|feature| {
                std::iter::once(feature.id.clone()).chain(
                    feature
                        .members
                        .iter()
                        .map(|member| member.feature_id.clone()),
                )
            });
            let other_local_closure_ids = pair
                .members
                .iter()
                .filter(|member_id| **member_id != source)
                .filter_map(|member_id| {
                    hardware
                        .instances
                        .iter()
                        .find(|instance| instance.id == *member_id)
                })
                .filter_map(|instance| instance.mechanical.as_ref())
                .filter_map(|config| config.closure_mounts.as_ref())
                .flat_map(|closures| closures.iter().map(|closure| closure.mount.id.clone()));
            Some(pair_ids.chain(other_local_closure_ids).collect())
        })
        .unwrap_or_default();
    let mut all_used = pair_taken.clone();
    for closure in &mounts {
        all_used.insert(closure.mount.id.clone());
    }
    instance_configuration_mut(doc, &source)?.closure_mounts = Some(Vec::new());
    let pair = &mut doc
        .hardware
        .as_mut()
        .ok_or("Physical instances are unavailable")?
        .pairs[pair_index];
    for mut closure in mounts {
        if pair_taken.contains(&closure.mount.id) {
            closure.mount.id = unique_pair_closure_id(&closure.mount.id, &all_used);
        }
        pair_taken.insert(closure.mount.id.clone());
        all_used.insert(closure.mount.id.clone());
        let id = closure.mount.id.clone();
        features::add_linked_feature(
            pair,
            MechanicalFeature {
                id,
                kind: MechanicalFeatureKind::ClosureMount,
                author: source.clone(),
                value: MechanicalFeatureValue::ClosureMount { closure },
                members: Vec::new(),
            },
        )?;
    }
    Ok(true)
}

fn unique_pair_closure_id(base: &str, used: &std::collections::BTreeSet<String>) -> String {
    let mut suffix = 2usize;
    loop {
        let candidate = format!("{base}_{suffix}");
        if !used.contains(&candidate) {
            return candidate;
        }
        suffix += 1;
    }
}

/// The pair an instance target belongs to, by its index in the document's pairs.
pub(super) fn paired_index(doc: &ProjectDoc, target: &MechanicalTarget) -> Option<usize> {
    match target {
        MechanicalTarget::Instance { instance_id } => pair_index(doc, instance_id),
        MechanicalTarget::Board { .. } => None,
    }
}

/// The generated ids added, removed or changed between two item lists.
///
/// An item counts when its id carries the generated prefix and no identical
/// item survives on the other side, so an edited generated part reports while
/// an untouched one stays silent.
fn generated_item_ids<T: PartialEq>(
    before: &[T],
    after: &[T],
    prefix: &str,
    id: impl Fn(&T) -> &str,
    ids: &mut std::collections::BTreeSet<String>,
) {
    for item in after {
        if id(item).starts_with(prefix) && !before.contains(item) {
            ids.insert(id(item).into());
        }
    }
    for item in before {
        if id(item).starts_with(prefix) && !after.iter().any(|entry| id(entry) == id(item)) {
            ids.insert(id(item).into());
        }
    }
}

/// Records the owners whose generated membership changed between two lists.
///
/// A board or layout reports when its generated part set differs, so a
/// projected hole moving between owners is attributed to both sides.
fn generated_membership_changed<T>(
    before: &[T],
    after: &[T],
    id: impl Fn(&T) -> &str,
    part_ids: impl Fn(&T) -> Option<&Vec<String>>,
    ids: &mut std::collections::BTreeSet<String>,
) {
    let part_ids = &part_ids;
    let generated_set = |ids: Option<&Vec<String>>| {
        ids.into_iter()
            .flatten()
            .filter(|id| id.starts_with(GENERATED_PART_PREFIX))
            .cloned()
            .collect::<std::collections::BTreeSet<_>>()
    };
    for item in after {
        let before_ids = before
            .iter()
            .find(|entry| id(entry) == id(item))
            .and_then(part_ids);
        if generated_set(before_ids) != generated_set(part_ids(item)) {
            ids.insert(id(item).into());
        }
    }
}

/// The generated part ids, generated definition ids and membership owners that
/// differ between two documents.
pub(super) fn generated_change_ids(before: &ProjectDoc, after: &ProjectDoc) -> Vec<String> {
    let mut ids = std::collections::BTreeSet::new();
    generated_item_ids(
        &before.parts,
        &after.parts,
        GENERATED_PART_PREFIX,
        |part| &part.id,
        &mut ids,
    );
    generated_item_ids(
        &before.definitions,
        &after.definitions,
        GENERATED_DEFINITION_PREFIX,
        |definition| &definition.id,
        &mut ids,
    );
    generated_membership_changed(
        &before.boards,
        &after.boards,
        |board| &board.id,
        |board| Some(&board.part_ids),
        &mut ids,
    );
    generated_membership_changed(
        &before.layouts,
        &after.layouts,
        |layout| &layout.id,
        |layout| Some(&layout.part_ids),
        &mut ids,
    );
    ids.into_iter().collect()
}

pub(super) fn dedup_changed(changed: &mut Vec<String>) {
    let mut seen = std::collections::BTreeSet::new();
    changed.retain(|id| seen.insert(id.clone()));
}

/// Resolves an edit target to its board id and optional physical instance.
pub(super) fn target_board_id(
    doc: &ProjectDoc,
    target: &MechanicalTarget,
) -> Result<String, String> {
    resolve_target(doc, target).map(|(board_id, _)| board_id)
}

pub(super) fn owner_id(target: &MechanicalTarget, board_id: &str) -> String {
    match target {
        MechanicalTarget::Board { .. } => board_id.to_string(),
        MechanicalTarget::Instance { instance_id } => instance_id.clone(),
    }
}
