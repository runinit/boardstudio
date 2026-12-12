//! Linked-feature lifecycle: local, omitted and rejoined pair feature members.

use super::super::features;
use super::super::inputs::{effective_document_with_contours, effective_inputs};
use super::projection::project_changed;
use super::types::{instance_configuration_mut, pair_at, pair_owner_ids, physical_hardware};
use crate::model::*;
use boardstudio_model::mechanical::change::{
    MechanicalChange, MechanicalEdit, MechanicalTarget, PairChange,
};

/// Applies one per-feature lifecycle action and projects the result.
pub(super) fn apply_feature_lifecycle(
    doc: &mut ProjectDoc,
    board_contours: &[BoardContours],
    edit: &MechanicalEdit,
) -> Result<Vec<String>, String> {
    let changed = match &edit.change {
        MechanicalChange::Pair(PairChange::MakeFeatureLocal {
            feature_id,
            instance_id,
        }) => make_feature_local(doc, board_contours, feature_id, instance_id)?,
        MechanicalChange::Pair(PairChange::OmitFeatureMember {
            feature_id,
            instance_id,
        }) => omit_feature_member(doc, board_contours, feature_id, instance_id)?,
        MechanicalChange::Pair(PairChange::RejoinFeatureMember {
            feature_id,
            instance_id,
            source_instance_id,
        }) => rejoin_feature_member(
            doc,
            board_contours,
            feature_id,
            instance_id,
            source_instance_id,
        )?,
        _ => return Err("The feature lifecycle was dispatched with another change.".into()),
    };
    if changed.is_empty() {
        return Ok(changed);
    }
    let mut changed = changed;
    project_changed(
        doc,
        board_contours,
        edit.mounting_hole.as_deref(),
        &mut changed,
    )?;
    Ok(changed)
}

/// The linked pair at `index`, or an error when the document has no hardware.
///
/// Pair edits resolve their index through [`locate_pair_feature`] or the topology
/// helpers before touching hardware, so a missing pair is a rejected edit rather
/// than a panic.
/// The mutable linked pair at `index`, or an error when the document has no hardware.
pub(super) fn pair_mut_at(
    doc: &mut ProjectDoc,
    index: usize,
) -> Result<&mut MechanicalMirrorPair, String> {
    doc.hardware
        .as_mut()
        .ok_or("Physical instances are unavailable")?
        .pairs
        .get_mut(index)
        .ok_or_else(|| "The mechanical pair is unavailable".into())
}

/// Where a linked feature lives and the state of one half.
pub(super) struct PairFeatureLocation {
    pub(super) pair_index: usize,
    pub(super) feature_index: usize,
    pub(super) state: MechanicalFeatureState,
}

pub(super) fn locate_pair_feature(
    doc: &ProjectDoc,
    instance_id: &str,
    feature_id: &str,
) -> Result<PairFeatureLocation, String> {
    let hardware = physical_hardware(doc)?;
    let pair_index = hardware
        .pairs
        .iter()
        .position(|pair| features::member_state(pair, instance_id, feature_id).is_some())
        .ok_or_else(|| {
            format!("Physical instance {instance_id:?} has no linked feature {feature_id:?}.")
        })?;
    let pair = &hardware.pairs[pair_index];
    let feature_index = pair
        .features
        .iter()
        .position(|feature| feature_member_id(feature, instance_id) == Some(feature_id))
        .ok_or_else(|| {
            format!(
                "Mechanical pair {:?} has no feature {feature_id:?}.",
                pair.id
            )
        })?;
    let state = features::member_state(pair, instance_id, feature_id)
        .ok_or("Mechanical feature state is unavailable")?;
    Ok(PairFeatureLocation {
        pair_index,
        feature_index,
        state,
    })
}

/// Materializes one half's visible geometry and makes it local.
///
/// A half that is already local is unchanged. The other half and every other
/// feature keep their state; the copied geometry replaces the same member
/// feature id in the half's ordinary configuration, so nothing moves. When the
/// selected half is the author, authorship moves to the other linked half with
/// the stored value re-expressed in that half's frame, so the pair keeps exactly
/// one linked author and the other half still derives the same geometry.
pub(super) fn make_feature_local(
    doc: &mut ProjectDoc,
    board_contours: &[BoardContours],
    feature_id: &str,
    instance_id: &str,
) -> Result<Vec<String>, String> {
    let location = locate_pair_feature(doc, instance_id, feature_id)?;
    match location.state {
        MechanicalFeatureState::Local => return Ok(Vec::new()),
        MechanicalFeatureState::Omitted => {
            return Err(format!(
                "Feature {feature_id:?} is omitted on {instance_id:?}; rejoin it before making it local."
            ));
        }
        MechanicalFeatureState::Linked => {}
    }
    let (kind, visible) = {
        let pair = pair_at(doc, location.pair_index)?.clone();
        let feature = &pair.features[location.feature_index];
        (
            feature.kind,
            materialize_feature_value(doc, board_contours, &pair, feature, instance_id)?,
        )
    };
    transfer_authorship(doc, board_contours, &location, instance_id)?;
    if let Some(value) = visible {
        let configuration = instance_configuration_mut(doc, instance_id)?;
        install_feature(configuration, kind, feature_id, &value)?;
    }
    features::make_local(
        pair_mut_at(doc, location.pair_index)?,
        instance_id,
        feature_id,
    )?;
    let mut changed = vec![feature_id.to_string(), instance_id.to_string()];
    changed.extend(pair_owner_ids(doc, location.pair_index)?);
    Ok(changed)
}

/// Removes one half's geometry and records a local omission.
///
/// The other half and every other feature keep their state. An already omitted
/// half is unchanged. When the selected half is the author, authorship moves to
/// the other linked half first, so the surviving half still derives the same
/// geometry with no second authored value.
pub(super) fn omit_feature_member(
    doc: &mut ProjectDoc,
    board_contours: &[BoardContours],
    feature_id: &str,
    instance_id: &str,
) -> Result<Vec<String>, String> {
    let location = locate_pair_feature(doc, instance_id, feature_id)?;
    if location.state == MechanicalFeatureState::Omitted {
        return Ok(Vec::new());
    }
    transfer_authorship(doc, board_contours, &location, instance_id)?;
    let kind = pair_at(doc, location.pair_index)?.features[location.feature_index].kind;
    remove_feature(
        instance_configuration_mut(doc, instance_id)?,
        kind,
        feature_id,
    );
    features::omit_member(
        pair_mut_at(doc, location.pair_index)?,
        instance_id,
        feature_id,
    )?;
    let mut changed = vec![feature_id.to_string(), instance_id.to_string()];
    changed.extend(pair_owner_ids(doc, location.pair_index)?);
    Ok(changed)
}

/// Moves a feature's authorship off `instance_id` when that half was the author.
///
/// The stored value is rewritten in the other linked half's frame, so that half
/// derives exactly the geometry it showed before and the pair keeps its single
/// authored value. A no-op when `instance_id` is not the author.
pub(super) fn transfer_authorship(
    doc: &mut ProjectDoc,
    board_contours: &[BoardContours],
    location: &PairFeatureLocation,
    instance_id: &str,
) -> Result<(), String> {
    let pair = pair_at(doc, location.pair_index)?.clone();
    let feature = &pair.features[location.feature_index];
    if feature.author != instance_id {
        return Ok(());
    }
    let other = pair
        .members
        .iter()
        .find(|member| member.as_str() != instance_id)
        .cloned()
        .ok_or("The mechanical pair has no other member.")?;
    let other_visible = materialize_feature_value(doc, board_contours, &pair, feature, &other)?
        .ok_or_else(|| {
            format!("Physical instance {other:?} has no linked geometry to author the feature.")
        })?;
    let pair = pair_mut_at(doc, location.pair_index)?;
    let feature = &mut pair.features[location.feature_index];
    feature.value = other_visible;
    feature.author = other;
    Ok(())
}

/// Clears one half's exception, adopting the chosen source's geometry.
///
/// The chosen source's visible (or local) geometry becomes the shared authored
/// value, the counterpart is derived from it through the pair map, and that
/// reflected geometry is installed on the rejoined half so it shows the reviewed
/// result immediately. The other half and every other feature keep their state.
pub(super) fn rejoin_feature_member(
    doc: &mut ProjectDoc,
    board_contours: &[BoardContours],
    feature_id: &str,
    instance_id: &str,
    source_instance_id: &str,
) -> Result<Vec<String>, String> {
    let location = locate_pair_feature(doc, instance_id, feature_id)?;
    if location.state == MechanicalFeatureState::Linked {
        return Ok(Vec::new());
    }
    let pair = pair_at(doc, location.pair_index)?.clone();
    if !pair
        .members
        .iter()
        .any(|member| member == source_instance_id)
    {
        return Err(format!(
            "Physical instance {source_instance_id:?} is not a member of mechanical pair {:?}.",
            pair.id
        ));
    }
    // The selected half may deliberately choose its own current geometry as the source,
    // so the reviewed result can keep that half's placement and re-derive the other.
    let kind = pair.features[location.feature_index].kind;
    let source_state =
        features::member_state(&pair, source_instance_id, feature_id).ok_or_else(|| {
            format!(
                "Physical instance {source_instance_id:?} has no linked feature {feature_id:?}."
            )
        })?;
    let source_value = match source_state {
        MechanicalFeatureState::Omitted => {
            return Err(format!(
                "Physical instance {source_instance_id:?} has no geometry for feature {feature_id:?}."
            ));
        }
        MechanicalFeatureState::Linked => {
            materialize_feature_value(
                doc,
                board_contours,
                &pair,
                &pair.features[location.feature_index],
                source_instance_id,
            )?
            .ok_or_else(|| {
                format!(
                    "Physical instance {source_instance_id:?} has no visible geometry for feature {feature_id:?}."
                )
            })?
        }
        MechanicalFeatureState::Local => find_feature_value(
            &effective_inputs(
                doc,
                board_contours,
                &MechanicalTarget::Instance {
                    instance_id: source_instance_id.into(),
                },
            )?
            .configuration,
            kind,
            feature_id,
        )
        .ok_or_else(|| {
            format!(
                "Physical instance {source_instance_id:?} has no local geometry for feature {feature_id:?}."
            )
        })?,
    };
    {
        let pair = pair_mut_at(doc, location.pair_index)?;
        let feature = &mut pair.features[location.feature_index];
        feature.value = source_value;
        feature.author = source_instance_id.to_string();
        features::rejoin_member(pair, instance_id, feature_id)?;
    }
    let derived = {
        let pair = pair_at(doc, location.pair_index)?;
        let feature = &pair.features[location.feature_index];
        if let Some(derived) = features::counterpart(pair, feature, source_instance_id)? {
            Some(derived)
        } else {
            // The chosen source may itself be a local exception. Its geometry is
            // now the shared authored value, so derive the counterpart from a
            // linked view without clearing the source's own exception.
            let mut probe = pair.clone();
            for member in &mut probe.features[location.feature_index].members {
                member.state = MechanicalFeatureState::Linked;
            }
            features::counterpart(
                &probe,
                &probe.features[location.feature_index],
                source_instance_id,
            )?
        }
    };
    // The pair is the single source for this feature again, so the half that is not the
    // source derives its reflected geometry on read; no copy is written back to a local
    // configuration. The derivation is still checked, so a source that cannot derive the
    // counterpart half is rejected. Choosing the selected half's own geometry makes the
    // other half the one that derives.
    let expected_counterpart = if source_instance_id == instance_id {
        pair.members
            .iter()
            .find(|member| *member != instance_id)
            .cloned()
    } else {
        Some(instance_id.to_string())
    };
    if let Some(derived) = derived
        && expected_counterpart.as_deref() != Some(derived.instance_id.as_str())
    {
        return Err("The rejoin source did not derive the counterpart half.".into());
    }
    // The pair owns the rejoined feature again, so the half's local copy must go:
    // a `Linked` member stores no geometry of its own.
    let member_feature_id = {
        let pair = pair_at(doc, location.pair_index)?;
        feature_member_id(&pair.features[location.feature_index], instance_id)
            .map(str::to_string)
            .ok_or_else(|| {
                format!(
                    "Physical instance {instance_id:?} has no record for feature {feature_id:?}."
                )
            })?
    };
    let configuration = instance_configuration_mut(doc, instance_id)?;
    remove_feature(configuration, kind, &member_feature_id);
    let mut changed = vec![
        feature_id.to_string(),
        instance_id.to_string(),
        source_instance_id.to_string(),
    ];
    changed.extend(pair_owner_ids(doc, location.pair_index)?);
    Ok(changed)
}

pub(super) fn feature_member_id<'a>(
    feature: &'a MechanicalFeature,
    instance_id: &str,
) -> Option<&'a str> {
    feature
        .members
        .iter()
        .find(|member| member.instance_id == instance_id)
        .map(|member| member.feature_id.as_str())
}

/// Materializes the destination-local anchor/value for a linked pair feature.
///
/// Magnetic rails authored on one half carry the author's `region_id`,
/// `outline_key`, and perimeter `anchor`. When materialized on the derived half
/// (make-local, authorship transfer, rejoin, unlink, or dissolve), resolve
/// the destination assembly on its contours so the local `MagneticRailAnchor`
/// targets the destination region and re-resolves cleanly without corner errors.
pub(super) fn materialize_feature_value(
    doc: &ProjectDoc,
    board_contours: &[BoardContours],
    pair: &MechanicalMirrorPair,
    feature: &MechanicalFeature,
    instance_id: &str,
) -> Result<Option<MechanicalFeatureValue>, String> {
    let Some(visible) = feature_visible_value(pair, feature, instance_id)? else {
        return Ok(None);
    };
    if feature.kind == MechanicalFeatureKind::MagneticRail && feature.author != instance_id {
        let target = MechanicalTarget::Instance {
            instance_id: instance_id.to_owned(),
        };
        let (effective_doc, contours) =
            effective_document_with_contours(doc, &target, board_contours)?;
        if !contours.is_empty()
            && let Some(member_feature_id) = feature_member_id(feature, instance_id)
        {
            let (unlinked, suppressed) = match &feature.value {
                MechanicalFeatureValue::MagneticRail { rail } => (rail.unlinked, rail.suppressed),
                _ => (false, false),
            };
            let assembly = crate::mechanical::resolve(&effective_doc, &contours);
            if let Some(resolved) = assembly
                .magnetic_rails
                .iter()
                .find(|rail| rail.id == member_feature_id)
            {
                return Ok(Some(MechanicalFeatureValue::MagneticRail {
                    rail: MagneticRailAnchor {
                        id: resolved.id.clone(),
                        region_id: resolved.region_id.clone(),
                        outline_key: resolved.outline_key.clone(),
                        anchor: resolved.anchor,
                        length: Some(resolved.length),
                        placement: Some(GasketPlacement::User),
                        unlinked,
                        suppressed,
                    },
                }));
            }
            let project_onto_destination = |at: Vec2, fallback_key: String| {
                let (dest_region_id, dest_anchor) =
                    crate::mechanical::gasket::shared::project_anchor_on_tracks(
                        &assembly.gasket_tracks,
                        at,
                    )?;
                let nominal = if !assembly.nominal_plate_contours.is_empty() {
                    assembly.nominal_plate_contours.as_slice()
                } else {
                    contours.as_slice()
                };
                let dest_rings = crate::mechanical::gasket::shared::outer_rings(nominal);
                let board_id = effective_doc
                    .mechanical
                    .as_ref()
                    .map(|cfg| cfg.board_id.as_str())
                    .unwrap_or_default();
                let dest_outline_key = dest_rings
                    .iter()
                    .enumerate()
                    .find(|(index, ring)| {
                        crate::mechanical::gasket::shared::region_id(
                            &effective_doc,
                            board_id,
                            ring,
                            *index,
                        ) == dest_region_id
                    })
                    .map(|(_, ring)| crate::mechanical::gasket::shared::outline_key(ring))
                    .unwrap_or(fallback_key);
                Some((dest_region_id, dest_outline_key, dest_anchor))
            };
            if suppressed
                && let Some(config) = effective_doc.mechanical.as_ref()
                && let Ok(pair_features) = crate::mechanical::inputs::resolved_pair_gasket_features(
                    doc,
                    board_contours,
                    &target,
                    config,
                )
                && let Some(reflected_sup) = pair_features
                    .suppressed_magnetic_rails
                    .into_iter()
                    .find(|sup| sup.id == member_feature_id)
                && let Some((dest_region_id, dest_outline_key, dest_anchor)) =
                    project_onto_destination(reflected_sup.at, String::new())
            {
                return Ok(Some(MechanicalFeatureValue::MagneticRail {
                    rail: MagneticRailAnchor {
                        id: reflected_sup.id,
                        region_id: dest_region_id,
                        outline_key: dest_outline_key,
                        anchor: dest_anchor,
                        length: reflected_sup.length,
                        placement: Some(GasketPlacement::User),
                        unlinked,
                        suppressed: true,
                    },
                }));
            }
            // When author contours were supplied externally via `board_contours`
            // (distinct two-board pairs without stored `doc.outlines`), resolve the
            // reflected rail through `effective_inputs` and project it onto this
            // half's resolved perimeter tracks.
            if let Ok(inputs) = effective_inputs(doc, board_contours, &target)
                && let Some(reflected) = inputs
                    .magnetic_rails
                    .into_iter()
                    .find(|rail| rail.id == member_feature_id)
                && let Some((dest_region_id, dest_outline_key, dest_anchor)) =
                    project_onto_destination(reflected.at, reflected.outline_key)
            {
                return Ok(Some(MechanicalFeatureValue::MagneticRail {
                    rail: MagneticRailAnchor {
                        id: reflected.id,
                        region_id: dest_region_id,
                        outline_key: dest_outline_key,
                        anchor: dest_anchor,
                        length: Some(reflected.length),
                        placement: Some(GasketPlacement::User),
                        unlinked,
                        suppressed,
                    },
                }));
            }
        }
    }
    Ok(Some(visible))
}

/// One half's visible geometry for a linked feature, or `None` when that half
/// owns its geometry locally or is omitted.
pub(super) fn feature_visible_value(
    pair: &MechanicalMirrorPair,
    feature: &MechanicalFeature,
    instance_id: &str,
) -> Result<Option<MechanicalFeatureValue>, String> {
    let member = feature
        .members
        .iter()
        .find(|member| member.instance_id == instance_id)
        .ok_or_else(|| {
            format!(
                "Mechanical feature {:?} has no record for {instance_id:?}.",
                feature.id
            )
        })?;
    match member.state {
        MechanicalFeatureState::Linked => {
            if feature.author == instance_id {
                Ok(Some(feature.value.clone()))
            } else {
                Ok(features::counterpart(pair, feature, &feature.author)?
                    .map(|derived| derived.value))
            }
        }
        MechanicalFeatureState::Local | MechanicalFeatureState::Omitted => Ok(None),
    }
}

/// The pair and both member instances a pair-record change touched.
pub(super) fn find_feature_value(
    configuration: &MechanicalConfiguration,
    kind: MechanicalFeatureKind,
    feature_id: &str,
) -> Option<MechanicalFeatureValue> {
    match kind {
        MechanicalFeatureKind::Mount => configuration
            .mounts
            .iter()
            .find(|mount| mount.id == feature_id)
            .cloned()
            .map(|mount| MechanicalFeatureValue::Mount { mount }),
        MechanicalFeatureKind::ClosureMount => configuration
            .closure_mounts
            .as_ref()?
            .iter()
            .find(|closure| closure.mount.id == feature_id)
            .cloned()
            .map(|closure| MechanicalFeatureValue::ClosureMount { closure }),
        MechanicalFeatureKind::Opening => configuration
            .openings
            .as_ref()?
            .iter()
            .find(|opening| opening.id == feature_id)
            .cloned()
            .map(|opening| MechanicalFeatureValue::Opening { opening }),
        MechanicalFeatureKind::GasketSupport => configuration
            .gasket_supports
            .iter()
            .find(|anchor| anchor.id == feature_id)
            .cloned()
            .map(|anchor| MechanicalFeatureValue::GasketSupport { anchor }),
        MechanicalFeatureKind::MagneticRail => configuration
            .magnetic_rails
            .as_ref()?
            .iter()
            .find(|rail| rail.id == feature_id)
            .cloned()
            .map(|rail| MechanicalFeatureValue::MagneticRail { rail }),
    }
}

pub use crate::mechanical::features::{install_feature, remove_feature};
