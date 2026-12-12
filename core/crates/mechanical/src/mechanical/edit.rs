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
    reset_to_defaults, unlink_mirror_pair,
};
use projection::{dedup_changed, target_board_id};
pub use types::MechanicalEditDisposition;

/// Per-region summary of auto-placed PCB gasket tabs gained or lost by one
/// preview: `authored_count` source tabs live on the region ring,
/// `mirrored_count` arrive via mirror projection from `mirrored_from`.
#[derive(Clone, Debug, PartialEq)]
pub struct GasketTabRegionSummary {
    pub region_id: String,
    pub label: String,
    pub authored_count: usize,
    pub mirrored_count: usize,
    pub mirrored_from: Option<String>,
}

/// One semantic dependent change computed by staging mechanical edit(s)
/// against an accepted document without mutating it.
#[derive(Clone, Debug, PartialEq)]
pub enum MechanicalDependentChange {
    ArchitectureChanged,
    TrayProfileReset,
    TrayRimHeightReset,
    IntegratedPlateFrameCleared,
    AutoPlacedGasketTabs {
        part_ids: Vec<String>,
        regions: Vec<GasketTabRegionSummary>,
    },
    RemovedAutoGasketTabs {
        part_ids: Vec<String>,
        regions: Vec<GasketTabRegionSummary>,
    },
    ProcessNormalized {
        part_ids: Vec<String>,
    },
}

/// Revision-bound diff computed by staging mechanical edit(s) over Core's
/// `apply_staged` without mutating the accepted document.
#[derive(Clone, Debug, PartialEq)]
pub struct MechanicalEditPreview {
    pub base_revision: u64,
    pub disposition: MechanicalEditDisposition,
    pub changed_ids: Vec<String>,
    pub dependent_changes: Vec<MechanicalDependentChange>,
}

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

/// Applies a sequence of mechanical edits atomically in one transaction.
/// If any edit fails, `doc` is left untouched.
pub fn apply_batch_with_ledger(
    doc: &mut ProjectDoc,
    board_contours: &[BoardContours],
    edits: &[MechanicalEdit],
    identities: &MechanicalIdentityLedger,
) -> Result<Vec<String>, String> {
    let mut next = doc.clone();
    let mut changed = Vec::new();
    for edit in edits {
        changed.extend(apply_staged(&mut next, board_contours, edit, identities)?);
    }
    dedup_changed(&mut changed);
    *doc = next;
    Ok(changed)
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
    if let Some(disposition) = edit_precheck(document, board_contours, edit) {
        return Ok(disposition);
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

/// Stages one typed mechanical edit against `document` at `expected_revision`
/// and computes the resulting dependent changes without mutating `document`.
pub fn preview_edit(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    expected_revision: u64,
    edit: &MechanicalEdit,
) -> Result<MechanicalEditPreview, String> {
    preview_edits(
        document,
        board_contours,
        expected_revision,
        std::slice::from_ref(edit),
    )
}

/// Stages a sequence of typed mechanical edits against `document` at
/// `expected_revision` and computes all dependent changes without mutating
/// `document`.
pub fn preview_edits(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    expected_revision: u64,
    edits: &[MechanicalEdit],
) -> Result<MechanicalEditPreview, String> {
    if document.revision != expected_revision {
        return Err(format!(
            "Document revision {} does not match expected revision {expected_revision}.",
            document.revision
        ));
    }
    let Some(first) = edits.first() else {
        return Ok(MechanicalEditPreview {
            base_revision: document.revision,
            disposition: MechanicalEditDisposition::Unchanged,
            changed_ids: Vec::new(),
            dependent_changes: Vec::new(),
        });
    };
    if let Some(disposition) = edit_precheck(document, board_contours, first) {
        return Ok(MechanicalEditPreview {
            base_revision: document.revision,
            disposition,
            changed_ids: Vec::new(),
            dependent_changes: Vec::new(),
        });
    }
    let target = &first.target;
    if edits.iter().any(|edit| edit.target != *target) {
        return Err("Mechanical edit previews require all edits to share one target.".into());
    }
    let before_config = effective_inputs_inner(document, board_contours, target, false)
        .ok()
        .map(|inputs| inputs.configuration);
    let mut next = document.clone();
    let mut changed_ids = Vec::new();
    for edit in edits {
        if let Some(disposition) = edit_precheck(&next, board_contours, edit)
            && disposition == MechanicalEditDisposition::Retire
        {
            return Ok(MechanicalEditPreview {
                base_revision: document.revision,
                disposition,
                changed_ids: Vec::new(),
                dependent_changes: Vec::new(),
            });
        }
        changed_ids.extend(apply_staged(
            &mut next,
            board_contours,
            edit,
            &MechanicalIdentityLedger::default(),
        )?);
    }
    dedup_changed(&mut changed_ids);
    if changed_ids.is_empty() {
        return Ok(MechanicalEditPreview {
            base_revision: document.revision,
            disposition: MechanicalEditDisposition::Unchanged,
            changed_ids,
            dependent_changes: Vec::new(),
        });
    }
    let after_config = effective_inputs_inner(&next, board_contours, target, false)
        .ok()
        .map(|inputs| inputs.configuration);
    let dependent_changes = collect_dependent_changes(
        document,
        before_config.as_ref(),
        after_config.as_ref(),
        &next,
        board_contours,
        edits,
    );
    Ok(MechanicalEditPreview {
        base_revision: document.revision,
        disposition: MechanicalEditDisposition::Changed,
        changed_ids,
        dependent_changes,
    })
}

fn edit_precheck(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    edit: &MechanicalEdit,
) -> Option<MechanicalEditDisposition> {
    // A target that no longer exists retires: the queued intent was authored
    // against an entity that has since been removed, so it must be dropped rather
    // than redirected at whatever now occupies its place.
    if !target_exists(document, &edit.target) {
        return Some(MechanicalEditDisposition::Retire);
    }
    // Pending settings and feature edits retire when their construction is
    // disabled or otherwise unavailable. Explicit lifecycle edits still apply.
    if !matches!(
        edit.change,
        MechanicalChange::Enable | MechanicalChange::Disable
    ) {
        let Ok(inputs) = effective_inputs_inner(document, board_contours, &edit.target, false)
        else {
            return Some(MechanicalEditDisposition::Retire);
        };
        // A queued edit must never be redirected at whatever later addition reused the identity.
        if addressed_entity_is_gone(&inputs.configuration, &edit.change) {
            return Some(MechanicalEditDisposition::Retire);
        }
    }
    None
}

/// A tray's non-default profile and explicit rim height; `None` when unset or not a tray.
fn tray_overrides(architecture: &EnclosureArchitecture) -> (Option<TrayProfile>, Option<f64>) {
    match architecture {
        EnclosureArchitecture::Tray {
            profile,
            rim_height_mm,
        } => (
            (*profile != TrayProfile::default()).then_some(*profile),
            *rim_height_mm,
        ),
        _ => (None, None),
    }
}

fn collect_dependent_changes(
    before_doc: &ProjectDoc,
    before_config: Option<&MechanicalConfiguration>,
    after_config: Option<&MechanicalConfiguration>,
    after_doc: &ProjectDoc,
    board_contours: &[BoardContours],
    edits: &[MechanicalEdit],
) -> Vec<MechanicalDependentChange> {
    let mut changes = Vec::new();
    if let (Some(before), Some(after)) = (before_config, after_config) {
        if before.architecture != after.architecture {
            changes.push(MechanicalDependentChange::ArchitectureChanged);
        }
        let (before_profile, before_rim) = tray_overrides(&before.architecture);
        let (after_profile, after_rim) = tray_overrides(&after.architecture);
        if before_profile.is_some() && after_profile.is_none() {
            changes.push(MechanicalDependentChange::TrayProfileReset);
        }
        if before_rim.is_some() && after_rim.is_none() {
            changes.push(MechanicalDependentChange::TrayRimHeightReset);
        }
        if super::rules::integrated_plate_frame(before)
            && !super::rules::integrated_plate_frame(after)
        {
            changes.push(MechanicalDependentChange::IntegratedPlateFrameCleared);
        }
        let is_direct_process_edit = edits.iter().any(|edit| {
            matches!(
                edit.change,
                MechanicalChange::AddProcessOverride { .. }
                    | MechanicalChange::RemoveProcessOverride { .. }
                    | MechanicalChange::SetProcessMethod { .. }
                    | MechanicalChange::SetProcessMaterial { .. }
                    | MechanicalChange::SetManufacturingPreset { .. }
                    | MechanicalChange::SetProcessThickness { .. }
            )
        });
        if !is_direct_process_edit && before.part_processes != after.part_processes {
            let mut normalized = std::collections::BTreeSet::new();
            let before_procs = before.part_processes.as_deref().unwrap_or_default();
            let after_procs = after.part_processes.as_deref().unwrap_or_default();
            for entry in after_procs {
                if !before_procs.contains(entry) {
                    normalized.insert(entry.part_id.clone());
                }
            }
            for entry in before_procs {
                if !after_procs
                    .iter()
                    .any(|other| other.part_id == entry.part_id)
                {
                    normalized.insert(entry.part_id.clone());
                }
            }
            if !normalized.is_empty() {
                changes.push(MechanicalDependentChange::ProcessNormalized {
                    part_ids: normalized.into_iter().collect(),
                });
            }
        }
    }
    if let Some(first) = edits.first()
        && let Ok(board_id) = target_board_id(after_doc, &first.target)
    {
        let (placed_ids, placed_regions) =
            gasket_tab_delta(before_doc, after_doc, board_contours, &board_id, true);
        if !placed_ids.is_empty() {
            changes.push(MechanicalDependentChange::AutoPlacedGasketTabs {
                part_ids: placed_ids,
                regions: placed_regions,
            });
        }
        let (removed_ids, removed_regions) =
            gasket_tab_delta(before_doc, after_doc, board_contours, &board_id, false);
        if !removed_ids.is_empty() {
            changes.push(MechanicalDependentChange::RemovedAutoGasketTabs {
                part_ids: removed_ids,
                regions: removed_regions,
            });
        }
    }
    changes
}

fn is_preview_gasket_tab(doc: &ProjectDoc, part: &Part) -> bool {
    part.id.starts_with("gasket-tab/")
        || doc.definitions.iter().any(|definition| {
            definition.id == part.definition_id
                && super::gasket::shared::is_gasket_tab_definition(definition)
        })
}

/// Gasket-tab parts gained (`placed`) or lost by one preview, with per-region
/// summaries: canonical ids in document order, then their mirror-projected
/// copies in projected order, against the target board's rings. Tabs without
/// an edge anchor (degenerate-ring placements) stay in `part_ids` but out of
/// `regions`; second-board copies list in `part_ids` only.
fn gasket_tab_delta(
    before_doc: &ProjectDoc,
    after_doc: &ProjectDoc,
    board_contours: &[BoardContours],
    board_id: &str,
    placed: bool,
) -> (Vec<String>, Vec<GasketTabRegionSummary>) {
    use super::gasket::shared::{
        is_auto_placed_gasket_tab, outer_rings, region_id, same_board_mirror_rings,
    };
    let (source_doc, counter_doc) = if placed {
        (after_doc, before_doc)
    } else {
        (before_doc, after_doc)
    };
    let counter_ids: std::collections::BTreeSet<&str> = counter_doc
        .parts
        .iter()
        .map(|part| part.id.as_str())
        .collect();
    let canonical: Vec<&Part> = source_doc
        .parts
        .iter()
        .filter(|part| {
            !counter_ids.contains(part.id.as_str())
                && is_preview_gasket_tab(source_doc, part)
                && is_auto_placed_gasket_tab(part)
        })
        .collect();
    if canonical.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let canonical_ids: std::collections::BTreeSet<&str> =
        canonical.iter().map(|part| part.id.as_str()).collect();
    let projected = boardstudio_core_mirrored_half::project_document(source_doc);
    let geometry = projected.geometry();
    let source_ids: std::collections::BTreeSet<&str> = source_doc
        .parts
        .iter()
        .map(|part| part.id.as_str())
        .collect();
    let mut part_ids: Vec<String> = canonical.iter().map(|part| part.id.clone()).collect();
    let mut derived: Vec<&Part> = Vec::new();
    for part in &geometry.parts {
        if source_ids.contains(part.id.as_str()) {
            continue;
        }
        let derives_from_delta =
            boardstudio_model::mirrored_half::derived_part(source_doc, &part.id)
                .is_some_and(|(_, source, _)| canonical_ids.contains(source));
        if derives_from_delta {
            part_ids.push(part.id.clone());
            derived.push(part);
        }
    }
    // Region roots from the edge anchors (board-space by construction); the
    // accepted contours serve both directions since tabs never move the base.
    let (contours, _) = super::inputs::case_contours(source_doc, board_contours, board_id);
    let rings = outer_rings(&contours);
    let root_of = |part: &Part| {
        part.anchor.as_ref()?.edge.as_ref().map(|edge| {
            let [x, y] = [edge.reference.x, edge.reference.y];
            let [ox, oy] = [edge.outward.x, edge.outward.y];
            Vec2 {
                x: x - ox,
                y: y - oy,
            }
        })
    };
    let ring_of = |root: Vec2| {
        rings
            .iter()
            .position(|ring| super::inside_outline(root, std::slice::from_ref(ring)))
    };
    let mut authored = vec![0usize; rings.len()];
    let mut mirrored = vec![0usize; rings.len()];
    for part in canonical.iter().chain(derived.iter()) {
        let is_derived = !canonical_ids.contains(part.id.as_str());
        if let Some(root) = root_of(part)
            && let Some(index) = ring_of(root)
        {
            if is_derived {
                mirrored[index] += 1;
            } else {
                authored[index] += 1;
            }
        }
    }
    // Region attribution runs on the projected document so destination
    // halves resolve their layout names even while canonically empty.
    let region_ids: Vec<String> = rings
        .iter()
        .enumerate()
        .map(|(index, ring)| region_id(geometry, board_id, ring, index))
        .collect();
    let mirror_sources: std::collections::BTreeMap<usize, usize> =
        same_board_mirror_rings(geometry, board_id, &rings)
            .into_iter()
            .map(|(source, destination, _)| (destination, source))
            .collect();
    let label_of = |region: &str| {
        geometry
            .layouts
            .iter()
            .find(|layout| layout.id == region && layout.board_id == board_id)
            .map(|layout| layout.name.clone())
            .unwrap_or_else(|| region.to_owned())
    };
    let mut regions = Vec::new();
    for (index, region_id) in region_ids.iter().enumerate() {
        if authored[index] == 0 && mirrored[index] == 0 {
            continue;
        }
        let mirrored_from = if mirrored[index] > 0 {
            mirror_sources
                .get(&index)
                .and_then(|source| region_ids.get(*source).cloned())
        } else {
            None
        };
        regions.push(GasketTabRegionSummary {
            region_id: region_id.clone(),
            label: label_of(region_id),
            authored_count: authored[index],
            mirrored_count: mirrored[index],
            mirrored_from,
        });
    }
    (part_ids, regions)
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
        MechanicalChange::Disable => disable(doc, board_contours, &edit.target, &board_id, edit),
        MechanicalChange::ResetToDefaults => {
            reset_to_defaults(doc, board_contours, &edit.target, &board_id, edit)
        }
        MechanicalChange::InitializeClosures => {
            initialize_closures(doc, board_contours, &edit.target, &board_id, edit)
        }
        MechanicalChange::LinkMirrorPair { .. } => link_mirror_pair(doc, &board_id, edit),
        MechanicalChange::UnlinkMirrorPair { .. } => {
            unlink_mirror_pair(doc, board_contours, &board_id, edit)
        }
        MechanicalChange::RemovePhysicalInstance => {
            remove_physical_instance(doc, board_contours, edit)
        }
        MechanicalChange::MakeFeatureLocal { .. }
        | MechanicalChange::OmitFeatureMember { .. }
        | MechanicalChange::RejoinFeatureMember { .. } => {
            apply_feature_lifecycle(doc, board_contours, edit)
        }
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

#[cfg(test)]
mod preview_tests {
    use super::*;
    use crate::test_support::{board, configuration, definition, part_at, rectangle};

    fn board_target() -> MechanicalTarget {
        MechanicalTarget::Board {
            board_id: "board".into(),
        }
    }

    #[test]
    fn preview_rejects_stale_revision_without_mutating() {
        let mut doc = ProjectDoc::empty("doc", "Fixture");
        doc.revision = 4;
        doc.boards.push(board("board", vec![], 1.6));
        doc.mechanical = Some(configuration("board"));
        let edit = MechanicalEdit {
            target: board_target(),
            change: MechanicalChange::SetArchitecture(Some(EnclosureArchitecture::Tray)),
            mounting_hole: None,
        };
        let err = preview_edit(&doc, &[], 3, &edit).unwrap_err();
        assert!(err.contains("4") && err.contains("3"), "{err}");
    }

    #[test]
    fn preview_detects_tray_resets_and_mount_change_without_mutating() {
        let mut doc = ProjectDoc::empty("doc", "Fixture");
        doc.revision = 7;
        doc.boards.push(board("board", vec![], 1.6));
        let mut config = configuration("board");
        config.architecture = Some(EnclosureArchitecture::Rigid {
            integrated_plate_frame: true,
            bottom_style: Some(MechanicalBottomStyle::Shell),
            middle_frame: false,
        });
        config.mount = MechanicalMount::Rigid;
        config.integrated_plate_frame = true;
        config.tray_profile = Some(TrayProfile::LowProfile);
        config.tray_rim_height = Some(6.5);
        doc.mechanical = Some(config);
        let original = doc.clone();

        let tray_preview = preview_edit(
            &doc,
            &[],
            7,
            &MechanicalEdit {
                target: board_target(),
                change: MechanicalChange::SetArchitecture(Some(EnclosureArchitecture::Tray)),
                mounting_hole: None,
            },
        )
        .unwrap();
        assert_eq!(tray_preview.base_revision, 7);
        assert_eq!(tray_preview.disposition, MechanicalEditDisposition::Changed);
        assert!(
            tray_preview
                .dependent_changes
                .contains(&MechanicalDependentChange::ArchitectureChanged)
        );
        assert!(tray_preview.dependent_changes.contains(
            &MechanicalDependentChange::MountChanged {
                from: MechanicalMount::Rigid,
                to: MechanicalMount::Tray,
            }
        ));
        assert!(
            tray_preview
                .dependent_changes
                .contains(&MechanicalDependentChange::TrayProfileReset)
        );
        assert!(
            tray_preview
                .dependent_changes
                .contains(&MechanicalDependentChange::TrayRimHeightReset)
        );
        assert_eq!(doc, original);

        let profile_preview = preview_edit(
            &doc,
            &[],
            7,
            &MechanicalEdit {
                target: board_target(),
                change: MechanicalChange::SetTrayProfile(TrayProfile::Recessed),
                mounting_hole: None,
            },
        )
        .unwrap();
        assert!(
            profile_preview
                .dependent_changes
                .contains(&MechanicalDependentChange::TrayRimHeightReset)
        );
        assert!(
            !profile_preview
                .dependent_changes
                .contains(&MechanicalDependentChange::TrayProfileReset)
        );
    }

    #[test]
    fn preview_detects_auto_placed_pcb_gasket_tabs_and_cleared_integrated_frame() {
        let mut switch = definition("switch", "switch", None);
        switch.keycap = Some(Vec2 { x: 18.0, y: 18.0 });
        let mut doc = ProjectDoc::empty("doc", "Fixture");
        doc.revision = 2;
        doc.boards
            .push(board("board", vec!["a".into(), "b".into()], 1.6));
        doc.parts = vec![
            part_at("a", "switch", 30.0, 20.0),
            part_at("b", "switch", 100.0, 20.0),
        ];
        doc.definitions = vec![switch];
        let mut config = configuration("board");
        config.mount = MechanicalMount::Rigid;
        config.integrated_plate_frame = true;
        config.architecture = Some(EnclosureArchitecture::Rigid {
            integrated_plate_frame: true,
            bottom_style: Some(MechanicalBottomStyle::Shell),
            middle_frame: false,
        });
        doc.mechanical = Some(config);
        let contours = vec![BoardContours {
            board_id: "board".into(),
            contours: vec![
                rectangle(0.0, 0.0, 60.0, 40.0),
                rectangle(70.0, 0.0, 130.0, 40.0),
            ],
        }];
        let original = doc.clone();

        let preview = preview_edit(
            &doc,
            &contours,
            2,
            &MechanicalEdit {
                target: board_target(),
                change: MechanicalChange::SetArchitecture(Some(
                    EnclosureArchitecture::floating_pcb_gasket_default(),
                )),
                mounting_hole: None,
            },
        )
        .unwrap();
        assert_eq!(preview.disposition, MechanicalEditDisposition::Changed);
        assert!(
            preview
                .dependent_changes
                .contains(&MechanicalDependentChange::IntegratedPlateFrameCleared)
        );
        assert!(
            preview
                .dependent_changes
                .contains(&MechanicalDependentChange::MountChanged {
                    from: MechanicalMount::Rigid,
                    to: MechanicalMount::Gasket,
                })
        );
        let (tabs, regions) = preview
            .dependent_changes
            .iter()
            .find_map(|change| match change {
                MechanicalDependentChange::AutoPlacedGasketTabs { part_ids, regions } => {
                    Some((part_ids, regions))
                }
                _ => None,
            })
            .expect("expected auto-placed gasket tabs in preview");
        assert_eq!(tabs.len(), 8);
        assert_eq!(
            regions,
            &vec![
                GasketTabRegionSummary {
                    region_id: "outline-0".into(),
                    label: "outline-0".into(),
                    authored_count: 4,
                    mirrored_count: 0,
                    mirrored_from: None,
                },
                GasketTabRegionSummary {
                    region_id: "outline-1".into(),
                    label: "outline-1".into(),
                    authored_count: 4,
                    mirrored_count: 0,
                    mirrored_from: None,
                },
            ]
        );
        assert_eq!(doc, original);
    }

    #[test]
    fn preview_reports_unchanged_and_retire_dispositions() {
        let mut doc = ProjectDoc::empty("doc", "Fixture");
        doc.revision = 5;
        doc.boards.push(board("board", vec![], 1.6));
        let mut config = configuration("board");
        config.architecture = Some(EnclosureArchitecture::Tray);
        config.mount = MechanicalMount::Tray;
        doc.mechanical = Some(config);

        let unchanged = preview_edit(
            &doc,
            &[],
            5,
            &MechanicalEdit {
                target: board_target(),
                change: MechanicalChange::SetArchitecture(Some(EnclosureArchitecture::Tray)),
                mounting_hole: None,
            },
        )
        .unwrap();
        assert_eq!(unchanged.disposition, MechanicalEditDisposition::Unchanged);
        assert!(unchanged.dependent_changes.is_empty());

        let retired = preview_edit(
            &doc,
            &[],
            5,
            &MechanicalEdit {
                target: MechanicalTarget::Board {
                    board_id: "missing".into(),
                },
                change: MechanicalChange::SetArchitecture(Some(EnclosureArchitecture::Tray)),
                mounting_hole: None,
            },
        )
        .unwrap();
        assert_eq!(retired.disposition, MechanicalEditDisposition::Retire);
        assert!(retired.dependent_changes.is_empty());
    }
}
