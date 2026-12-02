//! Settings staging, closure-mount initialization and generated closure projection.

use super::super::change::{
    MechanicalChange, MechanicalDimension, MechanicalEdit, MechanicalMountCollection,
    MechanicalTarget,
};
use super::super::features;
use super::super::inputs::{effective_document_with_contours, effective_inputs_inner};
use super::feature_lifecycle::physical_hardware;
use super::{
    AUTO_CLOSURE_PREFIX, GENERATED_DEFINITION_PREFIX, GENERATED_PART_PREFIX,
    MechanicalIdentityLedger, apply_change, instance_configuration_mut, pair_index, pair_owner_ids,
    persist, persist_edit, requires_projection, reserved_identity_floor,
};
use crate::model::*;

pub(super) fn apply_settings(
    doc: &mut ProjectDoc,
    board_contours: &[BoardContours],
    edit: &MechanicalEdit,
    change: &MechanicalChange,
    board_id: &str,
    identities: &MechanicalIdentityLedger,
) -> Result<Vec<String>, String> {
    validate_supplied_template(edit.mounting_hole.as_deref())?;
    let configure_battery = matches!(
        change,
        MechanicalChange::SetBatteryPreset(_)
            | MechanicalChange::SetBatteryPlacement { .. }
            | MechanicalChange::AutoPlaceBattery
    ) || matches!(
        change,
        MechanicalChange::SetDimension {
            field: MechanicalDimension::BatteryWidth
                | MechanicalDimension::BatteryDepth
                | MechanicalDimension::BatteryHeight
                | MechanicalDimension::BatteryCableWidth
                | MechanicalDimension::BatteryPositionX
                | MechanicalDimension::BatteryPositionY
                | MechanicalDimension::BatteryCableExitX
                | MechanicalDimension::BatteryCableExitY,
            ..
        }
    );
    let inputs = effective_inputs_inner(doc, board_contours, &edit.target, configure_battery)?;
    let automatic = inputs.automatic;
    let mut configuration = inputs.configuration;
    let before = configuration.clone();
    if automatic
        && matches!(
            change,
            MechanicalChange::AddMount {
                collection: MechanicalMountCollection::Suspension,
                ..
            } | MechanicalChange::SetMountDimension {
                collection: MechanicalMountCollection::Suspension,
                ..
            } | MechanicalChange::SetMountPosition {
                collection: MechanicalMountCollection::Suspension,
                ..
            } | MechanicalChange::SetMountKind {
                collection: MechanicalMountCollection::Suspension,
                ..
            } | MechanicalChange::RemoveMount {
                collection: MechanicalMountCollection::Suspension,
                ..
            }
        )
    {
        configuration.mounts =
            auto_suspension_mounts(doc, board_contours, &edit.target, &configuration)?;
    }
    let mut changed = Vec::new();
    let identity_floor =
        reserved_identity_floor(doc, &edit.target).merged(identities.floors(&edit.target));
    apply_change(
        &mut configuration,
        change,
        &mut *doc,
        board_contours,
        &edit.target,
        identity_floor,
        &mut changed,
    )?;
    // A first edit can persist the Auto configuration without a mounting-hole
    // template. Its absent closure list still resolves to read-time bosses.
    let (_, instance) = resolve_target(doc, &edit.target)?;
    let materializing = match instance {
        Some(instance) => instance.mechanical.is_none(),
        None => doc
            .mechanical
            .as_ref()
            .is_none_or(|config| config.board_id != board_id),
    };
    let needs_initialization = !matches!(
        change,
        MechanicalChange::SetAutoPortEnabled { .. }
            | MechanicalChange::SetManufacturingPreset { .. }
            | MechanicalChange::SetPartSocket { .. }
            | MechanicalChange::SetPartStackedOn { .. }
    ) && edit.mounting_hole.is_some()
        && configuration.closure_mounts.is_none()
        && configuration.mount != MechanicalMount::Gasket;
    // Part mounting edits change document parts without touching the stored
    // configuration, so their pushed part id - not configuration equality -
    // decides the no-op. The handler pushes only when the value differs.
    let part_mounting_changed = matches!(
        change,
        MechanicalChange::SetPartSocket { .. } | MechanicalChange::SetPartStackedOn { .. }
    ) && !changed.is_empty();
    if configuration == before && !needs_initialization && !materializing && !part_mounting_changed
    {
        return Ok(Vec::new());
    }
    // Whether projection needs a template is decided by the actual generated holes,
    // not by the change kind: removing the final generated hole creates nothing.
    let projection_required = requires_projection(change) || needs_initialization;
    changed.insert(0, owner_id(&edit.target, board_id));
    if needs_initialization {
        persist(doc, &edit.target, configuration.clone())?;
        let suggested =
            initialize_target_closures(doc, board_contours, &edit.target, &mut changed)?;
        configuration.closure_mounts = Some(suggested);
    }
    if automatic
        && configuration.mounts.is_empty()
        && !matches!(
            change,
            MechanicalChange::SetMountCollection {
                collection: MechanicalMountCollection::Suspension,
                ..
            } | MechanicalChange::RemoveMount {
                collection: MechanicalMountCollection::Suspension,
                ..
            }
        )
    {
        configuration.mounts =
            auto_suspension_mounts(doc, board_contours, &edit.target, &configuration)?;
    }
    // Route each changed value to the ownership that owns it: the pair's single
    // authored value for linked features, the pair or shared source for shared
    // construction, and the member's own configuration for everything local.
    persist_edit(doc, &edit.target, &before, configuration, &mut changed)?;
    if projection_required {
        project_changed(
            doc,
            board_contours,
            edit.mounting_hole.as_deref(),
            &mut changed,
        )?;
    }
    dedup_changed(&mut changed);
    Ok(changed)
}

fn auto_suspension_mounts(
    doc: &ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
    configuration: &MechanicalConfiguration,
) -> Result<Vec<Mount>, String> {
    if !configuration.mounts.is_empty()
        || !matches!(
            configuration.mount,
            MechanicalMount::Tray | MechanicalMount::Rigid
        )
        || super::super::construction::uses_sheet_bottom(configuration)
        || configuration.integrated_plate_frame
    {
        return Ok(Vec::new());
    }
    let (mut effective, contours) = effective_document_with_contours(doc, target, board_contours)?;
    effective.mechanical = Some(configuration.clone());
    effective.mechanical_auto = true;
    Ok(crate::mechanical::resolve(&effective, &contours).suggested_suspension_mounts)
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
    mounting_hole: Option<&PartDefinition>,
    changed: &mut Vec<String>,
) -> Result<(), String> {
    validate_supplied_template(mounting_hole)?;
    let projected = crate::mechanical::clearance::project_with_contours(
        doc.clone(),
        board_contours,
        mounting_hole,
    )?;
    changed.extend(generated_change_ids(doc, &projected));
    *doc = projected;
    dedup_changed(changed);
    Ok(())
}
/// Resolves the assembly from the proposed document and materializes its
/// suggested closure mounts onto the proposed configuration.
///
/// The caller must already have persisted the proposed configuration into the
/// target slot so [`effective_document_with_contours`] resolves the same stack the user is
/// configuring. Persisted mounts keep the resolver's dimensions and positions.
pub(super) fn initialize_closure_mounts(
    doc: &ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
) -> Result<Vec<Mount>, String> {
    let (effective, contours) = effective_document_with_contours(doc, target, board_contours)?;
    let assembly = crate::mechanical::resolve(&effective, &contours);
    // Only the suggested mounts come from the resolved assembly: the caller's edited
    // configuration is what gets persisted, so initializing cannot drop the field edits
    // the same operation just made (a legacy half's shared field, for example).
    Ok(closure_proposals(assembly.suggested_mounts))
}

pub(super) fn closure_proposals(mut mounts: Vec<Mount>) -> Vec<Mount> {
    for mount in &mut mounts {
        mount.id = format!("{AUTO_CLOSURE_PREFIX}{}", mount.id);
    }
    mounts
}

/// The closure list an initialization stores on the target's own configuration.
///
/// A half outside a pair proposes from its own outline, as before. A paired half never
/// proposes for itself: the pair's closure mounts are proposed once, from its construction
/// source, and linked to the pair (see [`link_pair_closure_proposals`]), so the half stores an
/// empty list of its own. `changed` gains the pair's ids when the pair gains closure mounts.
pub(super) fn initialize_target_closures(
    doc: &mut ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
    changed: &mut Vec<String>,
) -> Result<Vec<Mount>, String> {
    if let Some(pair_index) = paired_index(doc, target) {
        if link_pair_closure_proposals(doc, board_contours, pair_index)? {
            changed.extend(pair_owner_ids(doc, pair_index)?);
        }
        return Ok(Vec::new());
    }
    initialize_closure_mounts(doc, board_contours, target)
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
pub(super) fn link_pair_closure_proposals(
    doc: &mut ProjectDoc,
    board_contours: &[BoardContours],
    pair_index: usize,
) -> Result<bool, String> {
    let pair = doc
        .hardware
        .as_ref()
        .and_then(|hardware| hardware.pairs.get(pair_index))
        .ok_or("The mechanical pair is unavailable.")?;
    if pair
        .features
        .iter()
        .any(|feature| feature.kind == MechanicalFeatureKind::ClosureMount)
    {
        return Ok(false);
    }
    let source = pair
        .construction_source
        .clone()
        .unwrap_or_else(|| pair.members[0].clone());
    let target = MechanicalTarget::Instance {
        instance_id: source.clone(),
    };
    let configuration = effective_inputs_inner(doc, board_contours, &target, false)?.configuration;
    if configuration.mount == MechanicalMount::Gasket {
        return Ok(false);
    }
    let mounts = match configuration.closure_mounts.clone() {
        Some(mounts) => mounts,
        None => initialize_closure_mounts(doc, board_contours, &target)?,
    };
    instance_configuration_mut(doc, &source)?.closure_mounts = Some(Vec::new());
    let pair = &mut doc
        .hardware
        .as_mut()
        .ok_or("Physical instances are unavailable")?
        .pairs[pair_index];
    for mount in mounts {
        let id = mount.id.clone();
        features::add_linked_feature(
            pair,
            MechanicalFeature {
                id,
                kind: MechanicalFeatureKind::ClosureMount,
                author: source.clone(),
                value: MechanicalFeatureValue::Mount { mount },
                members: Vec::new(),
            },
        )?;
    }
    Ok(true)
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
pub fn resolve_target<'a>(
    doc: &'a ProjectDoc,
    target: &MechanicalTarget,
) -> Result<(String, Option<&'a PhysicalBoardInstance>), String> {
    match target {
        MechanicalTarget::Board { board_id } => Ok((board_id.clone(), None)),
        MechanicalTarget::Instance { instance_id } => {
            let hardware = physical_hardware(doc)?;
            let instance = hardware
                .instances
                .iter()
                .find(|instance| instance.id == *instance_id)
                .ok_or("The selected physical instance is unavailable")?;
            Ok((instance.board_id.clone(), Some(instance)))
        }
    }
}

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
