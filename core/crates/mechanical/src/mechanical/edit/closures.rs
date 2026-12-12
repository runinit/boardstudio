//! Settings staging and its pair-scoped persistence.

use super::super::features;
use super::super::inputs::effective_inputs_inner;
use super::changes::apply_change;
use super::feature_lifecycle::{find_feature_value, pair_mut_at, remove_feature};
use super::metadata::{ChangeMetadata, PairSyncScope, change_metadata};

use super::identity::{MechanicalIdentityLedger, reserved_identity_floor};
use super::projection::{
    auto_suspension_mounts, dedup_changed, initialize_target_closures, owner_id, project_changed,
    validate_supplied_template,
};
use super::types::{feature_ids, pair_at, pair_index, pair_owner_ids, persist};
use crate::mechanical::types::resolve_target;
use crate::model::*;
use boardstudio_model::mechanical::change::{MechanicalChange, MechanicalEdit, MechanicalTarget};

const FEATURE_KINDS: [MechanicalFeatureKind; 5] = [
    MechanicalFeatureKind::Mount,
    MechanicalFeatureKind::ClosureMount,
    MechanicalFeatureKind::Opening,
    MechanicalFeatureKind::GasketSupport,
    MechanicalFeatureKind::MagneticRail,
];

pub(super) fn apply_settings(
    doc: &mut ProjectDoc,
    board_contours: &[BoardContours],
    edit: &MechanicalEdit,
    change: &MechanicalChange,
    board_id: &str,
    identities: &MechanicalIdentityLedger,
) -> Result<Vec<String>, String> {
    validate_supplied_template(edit.mounting_hole.as_deref())?;
    let metadata = change_metadata(change);
    let inputs = effective_inputs_inner(
        doc,
        board_contours,
        &edit.target,
        metadata.configures_battery,
    )?;
    let automatic = inputs.automatic;
    let mut configuration = inputs.configuration;
    let before = configuration.clone();
    if automatic && metadata.materializes_auto_suspension {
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
    let needs_initialization = metadata.initializes_closures
        && edit.mounting_hole.is_some()
        && configuration.effective_closure_mounts().is_none()
        && !configuration.architecture.is_gasket();
    // Part mounting edits change document parts without touching the stored
    // configuration, so their pushed part id - not configuration equality -
    // decides the no-op. The handler pushes only when the value differs.
    let part_mounting_changed = metadata.touches_parts_only && !changed.is_empty();
    if configuration == before && !needs_initialization && !materializing && !part_mounting_changed
    {
        return Ok(Vec::new());
    }
    // Whether projection needs a template is decided by the actual generated holes,
    // not by the change kind: removing the final generated hole creates nothing.
    let projection_required = metadata.requires_projection || needs_initialization;
    changed.insert(0, owner_id(&edit.target, board_id));
    if needs_initialization {
        let suggested = initialize_target_closures(
            doc,
            board_contours,
            &edit.target,
            &configuration,
            &mut changed,
        )?;
        configuration.closure_mounts = Some(suggested);
    }
    if automatic && configuration.mounts.is_empty() && metadata.refills_auto_suspension {
        configuration.mounts =
            auto_suspension_mounts(doc, board_contours, &edit.target, &configuration)?;
    }
    // Route each changed value to the ownership that owns it: the pair's single
    // authored value for linked features, the pair for shared construction, and
    // the member's own configuration for everything local.
    let mut local = configuration.clone();
    if let MechanicalTarget::Instance { instance_id } = &edit.target
        && let Some(pair_index) = pair_index(doc, instance_id)
    {
        let scoped = PairSync::new(
            &metadata,
            automatic,
            needs_initialization,
            &before,
            &configuration,
        );
        debug_assert!(
            scoped.covers(&before, &configuration),
            "a paired settings edit changed a pair-owned domain outside its sync scope"
        );
        let sync = scoped.covering(&before, &configuration);
        let paired = PairedEdit {
            instance_id,
            pair_index,
            before: &before,
            after: &configuration,
        };
        persist_paired_feature_edit(doc, &paired, &sync, &mut local, &mut changed)?;
    }
    persist(doc, &edit.target, local)?;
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

/// The pair-owned domains one settings edit syncs on a paired half.
///
/// The change's [`PairSyncScope`] names the domain it authors, and its derived side
/// effects widen that: process normalization rewrites the shared `part_processes`,
/// Auto suspension materialization or refill writes suspension mounts, closure
/// initialization writes closure mounts, and an architecture change prunes gasket
/// closure mounts when it leaves a gasket. A placement draft commits through the
/// same typed `SetSuspensionMounts` / `SetClosureMounts` commands as every other
/// caller - each closure already carrying its `kind` and `region_id` - so each
/// authors exactly its one collection's kind.
struct PairSync {
    construction: bool,
    kinds: std::collections::BTreeSet<MechanicalFeatureKind>,
}

impl PairSync {
    fn new(
        metadata: &ChangeMetadata,
        automatic: bool,
        initializes_closures: bool,
        before: &MechanicalConfiguration,
        after: &MechanicalConfiguration,
    ) -> Self {
        let (construction, kinds): (bool, &[MechanicalFeatureKind]) = match &metadata.pair_sync {
            PairSyncScope::None => (false, &[]),
            PairSyncScope::SharedConstruction => (true, &[]),
            PairSyncScope::Feature(kind) => (false, std::slice::from_ref(kind)),
            PairSyncScope::Full => (true, &FEATURE_KINDS),
        };
        let mut kinds: std::collections::BTreeSet<_> = kinds.iter().copied().collect();
        if automatic && (metadata.materializes_auto_suspension || metadata.refills_auto_suspension)
        {
            kinds.insert(MechanicalFeatureKind::Mount);
        }
        if initializes_closures || before.architecture != after.architecture {
            kinds.insert(MechanicalFeatureKind::ClosureMount);
        }
        Self {
            construction: construction || metadata.normalizes_processes,
            kinds,
        }
    }

    /// The full scope: the shared construction and every feature kind.
    fn full() -> Self {
        Self {
            construction: true,
            kinds: FEATURE_KINDS.into_iter().collect(),
        }
    }

    /// This scope when it covers the edit, otherwise the full scope.
    ///
    /// Linked values are stripped from the member whatever the scope, so a domain
    /// the change metadata mis-scoped would otherwise drop its linked edit. The
    /// widening runs in every build profile; debug builds also assert on the miss
    /// before it reaches here.
    fn covering(self, before: &MechanicalConfiguration, after: &MechanicalConfiguration) -> Self {
        if self.covers(before, after) {
            self
        } else {
            Self::full()
        }
    }

    /// Whether every pair-owned domain outside this scope is unchanged, so routing
    /// by scope persists exactly what a full diff of all domains would.
    fn covers(&self, before: &MechanicalConfiguration, after: &MechanicalConfiguration) -> bool {
        let unchanged = |kind| {
            let ids = feature_ids(before, kind);
            ids == feature_ids(after, kind)
                && ids.iter().all(|id| {
                    find_feature_value(before, kind, id) == find_feature_value(after, kind, id)
                })
        };
        FEATURE_KINDS
            .into_iter()
            .all(|kind| self.kinds.contains(&kind) || unchanged(kind))
            && (self.construction
                || features::pair_construction(before) == features::pair_construction(after))
    }
}

/// One settings edit made from a paired half.
struct PairedEdit<'a> {
    instance_id: &'a str,
    pair_index: usize,
    before: &'a MechanicalConfiguration,
    after: &'a MechanicalConfiguration,
}

/// Propagates one edited effective configuration into its pair's ownership.
///
/// A linked feature belongs to its pair, so a change made from either member
/// updates the pair's single authored value (stored in the editing member's
/// frame) and never a second writable copy on the member. An ordinary delete of
/// a linked feature is the linked deletion: it removes both counterparts and the
/// relationship itself, while an explicit omit keeps a one-half exception. A
/// shared construction change is written to the pair. Only the domains in `sync`
/// are compared - the caller widens it with [`PairSync::covering`] first - and
/// every other field stays in the member's `local` configuration, which the
/// caller persists.
fn persist_paired_feature_edit(
    doc: &mut ProjectDoc,
    edit: &PairedEdit<'_>,
    sync: &PairSync,
    local: &mut MechanicalConfiguration,
    changed: &mut Vec<String>,
) -> Result<(), String> {
    let &PairedEdit {
        instance_id,
        pair_index,
        before,
        after,
    } = edit;
    // A change to a linked feature or to the pair's shared construction
    // changes the derived geometry both halves show, so the report names the
    // pair and both member instances.
    let mut pair_touched = false;
    let pair = pair_at(doc, pair_index)?.clone();
    for feature in &pair.features {
        let Some(member) = feature
            .members
            .iter()
            .find(|member| member.instance_id == instance_id)
        else {
            continue;
        };
        if member.state == MechanicalFeatureState::Linked && sync.kinds.contains(&feature.kind) {
            let after_value = find_feature_value(after, feature.kind, &member.feature_id);
            if after_value != find_feature_value(before, feature.kind, &member.feature_id) {
                pair_touched = true;
                let pair = pair_mut_at(doc, pair_index)?;
                match after_value {
                    Some(value) => {
                        // The editing member's frame authors the pair's
                        // single value; the other half derives from it.
                        let target = pair
                            .features
                            .iter_mut()
                            .find(|entry| entry.id == feature.id)
                            .ok_or("The mechanical feature is no longer in its pair.")?;
                        target.value = value;
                        target.author = instance_id.to_string();
                    }
                    None => {
                        // Ordinary delete of a linked feature removes both
                        // counterparts: the relationship itself goes. An
                        // explicit omit is what keeps a one-half exception.
                        features::remove_linked_feature(pair, &feature.id)?;
                    }
                }
            }
        }
        // A linked feature is never persisted on the member; a `Local`
        // exception stays in its ordinary configuration.
        if member.state != MechanicalFeatureState::Local {
            remove_feature(local, feature.kind, &member.feature_id);
        }
    }
    // Generic additions on a paired half join the pair by default, so both
    // halves show the new feature and neither keeps a private copy. Only
    // explicit exceptions (Make local) stay local.
    for &kind in &sync.kinds {
        let existing = feature_ids(before, kind);
        let added: std::collections::BTreeSet<String> = feature_ids(after, kind)
            .into_iter()
            .filter(|id| !existing.contains(id))
            .collect();
        for id in added {
            let Some(value) = find_feature_value(after, kind, &id) else {
                continue;
            };
            let pair = pair_mut_at(doc, pair_index)?;
            if pair.features.iter().any(|feature| feature.id == id) {
                continue;
            }
            pair_touched = true;
            remove_feature(local, kind, &id);
            features::add_linked_feature(
                pair,
                MechanicalFeature {
                    id,
                    kind,
                    author: instance_id.to_string(),
                    value,
                    members: Vec::new(),
                },
            )?;
        }
    }
    if sync.construction {
        let after_shared = features::pair_construction(after);
        if features::pair_construction(before) != after_shared {
            pair_touched = true;
            pair_mut_at(doc, pair_index)?.construction = after_shared;
        }
    }
    if pair_touched {
        changed.extend(pair_owner_ids(doc, pair_index)?);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::tests::{instance_config, linked_document};
    use super::*;
    use boardstudio_model::mechanical::change::OpeningChange;

    /// A linked mount move under change metadata mis-scoped to openings: the
    /// unwidened scope drops the linked edit, and `covering` widens it to `Full`
    /// so the pair receives it in every build profile.
    #[test]
    fn a_mis_scoped_paired_edit_widens_to_full_and_reaches_the_pair() {
        let doc = linked_document();
        let before = instance_config(&doc, "left");
        let mut after = before.clone();
        let moved = Vec2 { x: 9.0, y: 4.0 };
        after
            .mounts
            .iter_mut()
            .find(|mount| mount.id == "mount-1")
            .expect("the linked mount is visible on the editing half")
            .at = moved;
        let metadata = change_metadata(&MechanicalChange::Opening(OpeningChange::Add));
        assert_eq!(
            metadata.pair_sync,
            PairSyncScope::Feature(MechanicalFeatureKind::Opening)
        );
        let scoped = PairSync::new(&metadata, false, false, &before, &after);
        assert!(!scoped.covers(&before, &after));
        let index = pair_index(&doc, "left").expect("left is paired");
        let edit = PairedEdit {
            instance_id: "left",
            pair_index: index,
            before: &before,
            after: &after,
        };
        let linked_at = |doc: &ProjectDoc| {
            let pair = pair_at(doc, index).expect("pair");
            let feature = pair
                .features
                .iter()
                .find(|feature| {
                    feature.members.iter().any(|member| {
                        member.instance_id == "left" && member.feature_id == "mount-1"
                    })
                })
                .expect("linked mount feature");
            match &feature.value {
                MechanicalFeatureValue::Mount { mount } => mount.at,
                other => panic!("a linked suspension mount stores a mount: {other:?}"),
            }
        };
        let original = linked_at(&doc);
        assert_ne!(original, moved);

        let mut dropped = doc.clone();
        let mut local = after.clone();
        let mut changed = Vec::new();
        persist_paired_feature_edit(&mut dropped, &edit, &scoped, &mut local, &mut changed)
            .expect("persist");
        assert_eq!(
            linked_at(&dropped),
            original,
            "the unwidened scope drops the linked edit"
        );
        assert!(
            !local.mounts.iter().any(|mount| mount.id == "mount-1"),
            "the linked value is stripped from the member either way"
        );

        let widened = scoped.covering(&before, &after);
        assert!(widened.construction);
        assert_eq!(widened.kinds.len(), FEATURE_KINDS.len());
        let mut doc = doc;
        let mut local = after.clone();
        let mut changed = Vec::new();
        persist_paired_feature_edit(&mut doc, &edit, &widened, &mut local, &mut changed)
            .expect("persist");
        assert_eq!(linked_at(&doc), moved, "the widened scope reaches the pair");
        assert!(
            changed.iter().any(|id| id == "pair-left-right"),
            "{changed:?}"
        );
    }
}
