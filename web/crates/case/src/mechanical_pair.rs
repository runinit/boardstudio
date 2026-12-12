//! The Case view of a physical half's mechanical mirror pair, and the reviewed-input
//! fingerprint its per-feature actions are submitted with.
//!
//! Every row is derived from the accepted pair store, so there is no second mutable
//! relationship store. The fingerprint covers exactly the inputs a reviewed link or
//! rejoin depends on - membership, mapping, the chosen feature identity, its kind and
//! the value the result is derived from, plus the pair's shared construction when a
//! link consolidates it - so unrelated edits and revision changes leave a review valid
//! while a relevant input change retires it.
mod fingerprint;
pub use fingerprint::reviewed_fingerprint;

use boardstudio_application::CoreEngine;
use boardstudio_core_mechanical::mechanical::MechanicalTarget;
use boardstudio_core_mechanical::mechanical::change::{
    MechanicalChange, MechanicalEdit, MechanicalFeatureCorrespondence, PairChange,
};
use boardstudio_core_mechanical::mechanical::features;
use boardstudio_core_mechanical::mechanical::inputs::{MechanicalInputs, effective_inputs};
/// `MechanicalFeatureMember` is built directly only by the suite (reached through
/// `use super::*`); production code resolves members through `features::feature_member`.
#[cfg(test)]
use boardstudio_model::model::MechanicalFeatureMember;
use boardstudio_model::model::{
    BoardContours, EditCommand, EditOperation, EditPhase, MechanicalConfiguration,
    MechanicalFeature, MechanicalFeatureKind, MechanicalFeatureState, MechanicalFeatureValue,
    MechanicalMirrorPair, PartDefinition, Pose2, ProjectDoc, Vec2,
};
use std::rc::Rc;

/// One linked feature of the selected half's pair, as the accepted document stores it.
#[derive(Clone, Debug, PartialEq)]
pub struct MechanicalPairFeatureRow {
    /// The durable feature id of this half's member record.
    pub feature_id: String,
    pub kind: MechanicalFeatureKind,
    /// This half's accepted state: Linked, Local or Omitted.
    pub state: MechanicalFeatureState,
    /// The half this row was projected for.
    pub instance_id: String,
    /// The other half of the pair.
    pub counterpart_instance_id: String,
    /// The other half's durable feature id for the same linked feature.
    pub counterpart_feature_id: String,
    /// The geometry a rejoin would take from the counterpart, described for review.
    /// `None` when the counterpart owns no linked value to take.
    pub preview: Option<String>,
    /// The geometry this half itself shows, described for review. A local exception can
    /// be rejoined from its own current geometry, keeping this half's placement and
    /// re-deriving the other; an omitted half has none.
    pub own_geometry: Option<String>,
    /// The fingerprint of the accepted inputs this row's review was produced from. The
    /// rejoin submission carries it, so a relevant change between the displayed review
    /// and its execution retires the action instead of applying newer state.
    /// `None` when the reviewed inputs cannot be fingerprinted, which also disables it.
    pub rejoin_fingerprint: Option<String>,
}

/// The selected half's pair, with one row per linked feature.
#[derive(Clone, Debug, PartialEq)]
pub struct MechanicalPairProjection {
    pub pair_id: String,
    pub members: [String; 2],
    pub features: Vec<MechanicalPairFeatureRow>,
}

/// The selected half's pair projection, or `None` when it belongs to no pair.
pub fn pair_projection(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    instance_id: &str,
) -> Option<MechanicalPairProjection> {
    pair_projection_with_inputs(document, board_contours, instance_id, &|id| {
        uncached_member_inputs(document, board_contours, id)
    })
}

fn pair_projection_with_inputs(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    instance_id: &str,
    inputs: &dyn Fn(&str) -> Option<Rc<MechanicalInputs>>,
) -> Option<MechanicalPairProjection> {
    let hardware = document.hardware.as_ref()?;
    let pair = hardware
        .pairs
        .iter()
        .find(|pair| pair.members.iter().any(|member| member == instance_id))?;
    let counterpart = pair
        .members
        .iter()
        .find(|member| member.as_str() != instance_id)?;
    let features = pair
        .features
        .iter()
        .filter_map(|feature| {
            let member = features::feature_member(feature, instance_id)?;
            let counterpart_member = features::feature_member(feature, counterpart)?;
            Some(MechanicalPairFeatureRow {
                feature_id: member.feature_id.clone(),
                kind: feature.kind,
                state: member.state,
                instance_id: instance_id.to_owned(),
                counterpart_instance_id: counterpart.clone(),
                counterpart_feature_id: counterpart_member.feature_id.clone(),
                preview: rejoin_preview(inputs, feature, counterpart),
                own_geometry: rejoin_preview(inputs, feature, instance_id),
                rejoin_fingerprint: reviewed_fingerprint(
                    document,
                    board_contours,
                    &MechanicalChange::Pair(PairChange::RejoinFeatureMember {
                        feature_id: member.feature_id.clone(),
                        instance_id: instance_id.to_owned(),
                        source_instance_id: counterpart.clone(),
                    }),
                )
                .ok(),
            })
        })
        .collect();
    Some(MechanicalPairProjection {
        pair_id: pair.id.clone(),
        members: pair.members.clone(),
        features,
    })
}

/// One matched feature of a candidate link, with the geometry each half shows.
///
/// The reviewed source choice is per feature: it selects which half's accepted geometry
/// becomes the shared authored value, independently of the pair's construction source.
#[derive(Clone, Debug, PartialEq)]
pub struct MechanicalPairMatchedFeature {
    pub kind: MechanicalFeatureKind,
    pub first_feature_id: String,
    pub second_feature_id: String,
    /// The geometry the first (reviewed) half shows today.
    pub first_geometry: Option<String>,
    /// The geometry the other half shows today.
    pub second_geometry: Option<String>,
    /// The source this review starts from; the user may choose the other half per feature.
    pub source_instance_id: String,
}

/// One candidate link between the selected half and another physical instance.
#[derive(Clone, Debug, PartialEq)]
pub struct MechanicalPairLinkOption {
    pub pair_id: String,
    /// The selected half.
    pub instance_id: String,
    pub other_instance_id: String,
    pub other_name: String,
    /// The map the halves' declared transforms imply. `None` means the review must
    /// supply one for a translated or rotated distinct board frame.
    pub derived_mapping: Option<Pose2>,
    /// The construction source the review starts from.
    pub construction_source: String,
    /// The durable-id feature matches the link would consolidate. Features without a
    /// match stay local on their half.
    pub correspondences: Vec<MechanicalFeatureCorrespondence>,
    /// A short description of those matches, for the review.
    pub matched_features: String,
    /// The same matches with each half's geometry and the reviewed per-feature source.
    pub matched: Vec<MechanicalPairMatchedFeature>,
    /// The fingerprint of the accepted inputs this candidate's review was produced
    /// from. The link submission carries it for the same reason as a rejoin row's.
    pub reviewed_fingerprint: Option<String>,
    /// The complete proposed result on both halves, read from Core's own read path.
    /// `None` when the projection is unavailable; `preview_note` then says why.
    pub preview: Option<MechanicalLinkPreview>,
    /// Why the complete proposed result is unavailable, when it is.
    pub preview_note: Option<String>,
}

/// The candidate links the selected half can establish, from the accepted document.
///
/// Empty when the half already belongs to a pair or the document has no other
/// instance. Each option is the reviewable content of the link; establishing it is a
/// separate, reviewed submission.
pub fn pair_link_options(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    instance_id: &str,
    mounting_hole: Option<&PartDefinition>,
) -> Vec<MechanicalPairLinkOption> {
    pair_link_options_with_inputs(
        document,
        board_contours,
        instance_id,
        mounting_hole,
        &|id| uncached_member_inputs(document, board_contours, id),
    )
}

fn pair_link_options_with_inputs(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    instance_id: &str,
    mounting_hole: Option<&PartDefinition>,
    inputs: &dyn Fn(&str) -> Option<Rc<MechanicalInputs>>,
) -> Vec<MechanicalPairLinkOption> {
    let Some(hardware) = document.hardware.as_ref() else {
        return Vec::new();
    };
    if hardware
        .pairs
        .iter()
        .any(|pair| pair.members.iter().any(|member| member == instance_id))
    {
        return Vec::new();
    }
    hardware
        .instances
        .iter()
        .filter(|other| other.id != instance_id)
        .filter_map(|other| {
            let pair_id = format!("pair/{instance_id}");
            let review = boardstudio_web_catalogue::physical_setup::review_mirror_pair_link(
                document,
                &pair_id,
                instance_id,
                &other.id,
            )
            .ok()
            .flatten()?;
            // Each match names the geometry both halves show today and starts from the
            // reviewed half as its source; the user may choose the other half per feature.
            let matched = review
                .correspondences
                .iter()
                .map(|correspondence| {
                    let geometry = |half: &str, feature_id: &str| {
                        inputs(half).and_then(|inputs| {
                            configuration_feature(
                                &inputs.configuration,
                                correspondence.kind,
                                feature_id,
                            )
                            .map(|value| describe_value(correspondence.kind, &value))
                        })
                    };
                    MechanicalPairMatchedFeature {
                        kind: correspondence.kind,
                        first_feature_id: correspondence.first_feature_id.clone(),
                        second_feature_id: correspondence.second_feature_id.clone(),
                        first_geometry: geometry(instance_id, &correspondence.first_feature_id),
                        second_geometry: geometry(&other.id, &correspondence.second_feature_id),
                        source_instance_id: instance_id.to_owned(),
                    }
                })
                .collect::<Vec<_>>();
            // The reviewed payload names the source per feature explicitly.
            let reviewed_correspondences = review
                .correspondences
                .iter()
                .map(|correspondence| MechanicalFeatureCorrespondence {
                    source_instance_id: Some(instance_id.to_owned()),
                    ..correspondence.clone()
                })
                .collect::<Vec<_>>();
            // The complete proposed result comes from Core's own read path, read-only, and
            // only for the map the review actually uses. A candidate whose map the user
            // still has to enter is not projected here: showing a result computed from a
            // placeholder map would misstate a translated or rotated frame.
            let (preview, preview_note) = match review.derived_mapping {
                Some(mapping) => {
                    let reviewed = MechanicalChange::Pair(PairChange::Link {
                        pair_id: pair_id.clone(),
                        members: [instance_id.to_owned(), other.id.clone()],
                        mapping,
                        construction_source: review.construction_source.clone(),
                        correspondences: reviewed_correspondences.clone(),
                    });
                    match link_preview(
                        document,
                        board_contours,
                        &reviewed,
                        mounting_hole,
                    ) {
                        Ok(preview) => (Some(preview), None),
                        Err(reason) => (None, Some(reason)),
                    }
                }
                None => (
                    None,
                    Some(
                        "the reviewed map for this board frame is entered before the result is projected"
                            .to_owned(),
                    ),
                ),
            };
            // The fingerprint covers the accepted inputs the review was produced from;
            // the map and the source choices are the payload it is confirmed with.
            let reviewed_fingerprint = reviewed_fingerprint(
                document,
                board_contours,
                &MechanicalChange::Pair(PairChange::Link {
                    pair_id: pair_id.clone(),
                    members: [instance_id.to_owned(), other.id.clone()],
                    mapping: review.derived_mapping.unwrap_or(Pose2 {
                        at: Vec2::default(),
                        rotation: 0.0,
                    }),
                    construction_source: review.construction_source.clone(),
                    correspondences: reviewed_correspondences.clone(),
                }),
            )
            .ok();
            Some(MechanicalPairLinkOption {
                pair_id,
                instance_id: instance_id.to_owned(),
                other_instance_id: other.id.clone(),
                other_name: other.name.clone(),
                derived_mapping: review.derived_mapping,
                construction_source: review.construction_source,
                matched_features: matched_features(&review.correspondences),
                matched,
                correspondences: reviewed_correspondences,
                reviewed_fingerprint,
                preview,
                preview_note,
            })
        })
        .collect()
}

/// One half's read-only view of what a reviewed link produces.
#[derive(Clone, Debug, PartialEq)]
pub struct MechanicalLinkMemberPreview {
    pub instance_id: String,
    /// Every visible mechanical feature of that half after the link, described for the
    /// review. These come from Core's effective read of the projected result.
    pub features: Vec<String>,
    /// Findings the projected result carries for that half.
    pub findings: Vec<String>,
}

/// The complete proposed result of a reviewed link, for both halves.
#[derive(Clone, Debug, PartialEq)]
pub struct MechanicalLinkPreview {
    pub members: Vec<MechanicalLinkMemberPreview>,
}

/// Project what a reviewed link produces on both halves, read-only.
///
/// A disposable engine applies the reviewed typed edit to a clone of the accepted
/// document; the resulting document and scene are then read through Core's
/// effective-input path, so both halves' visible geometry and findings come from Core's
/// own rules. The transient result is never submitted, stored, carried in a payload or
/// given any ownership of accepted state: the confirmation still sends the typed
/// choices, ids and template against the operation-time accepted document.
pub fn link_preview(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    change: &MechanicalChange,
    mounting_hole: Option<&PartDefinition>,
) -> Result<MechanicalLinkPreview, String> {
    let MechanicalChange::Pair(PairChange::Link { members, .. }) = change else {
        return Err("Only a reviewed link has a two-half preview.".into());
    };
    let mut core = CoreEngine::new();
    core.open(document.clone())?;
    let edit = MechanicalEdit {
        target: MechanicalTarget::Instance {
            instance_id: members[0].clone(),
        },
        change: change.clone(),
        mounting_hole: mounting_hole.map(|template| Box::new(template.clone())),
    };
    let command = EditCommand {
        base_revision: document.revision,
        transaction_id: "pair-review".into(),
        phase: EditPhase::Commit,
        target_ids: members.to_vec(),
        operation: EditOperation::ApplyMechanicalEdit {
            edit: Box::new(edit),
        },
    };
    let projected = core.commit_edit(command)?.document;

    let mut previews = Vec::with_capacity(members.len());
    for instance_id in members {
        // Board outlines are the accepted ones: linking changes mechanical features,
        // not the board frames the effective read is based on.
        let inputs = effective_inputs(
            &projected,
            board_contours,
            &MechanicalTarget::Instance {
                instance_id: instance_id.clone(),
            },
        )?;
        let configuration = inputs.configuration;
        let mut features = Vec::new();
        for mount in &configuration.mounts {
            features.push(describe_value(
                MechanicalFeatureKind::Mount,
                &MechanicalFeatureValue::Mount {
                    mount: mount.clone(),
                },
            ));
        }
        for entry in configuration.active_closure_mounts() {
            features.push(describe_value(
                MechanicalFeatureKind::ClosureMount,
                &MechanicalFeatureValue::ClosureMount {
                    closure: entry.clone(),
                },
            ));
        }
        for opening in configuration.openings.as_deref().unwrap_or_default() {
            features.push(describe_value(
                MechanicalFeatureKind::Opening,
                &MechanicalFeatureValue::Opening {
                    opening: opening.clone(),
                },
            ));
        }
        // Gasket supports are stated from Core's resolved geometry - resolved on the
        // authoring half's contours and reflected here - never from the authored fraction,
        // which is not where the support lands. A support that is not linked yet has no
        // resolved placement, so it is named without inventing one.
        let resolved: std::collections::BTreeSet<&str> = inputs
            .gasket_supports
            .iter()
            .map(|support| support.id.as_str())
            .collect();
        for support in &inputs.gasket_supports {
            let mut row = format!(
                "Gasket support at ({:?}, {:?}) · {:?} × {:?} mm",
                support.at.x, support.at.y, support.length, support.width
            );
            if let Some(error) = support.fit_error.as_deref() {
                row.push_str(&format!(" · does not fit: {error}"));
            }
            features.push(row);
        }
        for anchor in configuration.gasket_supports.as_slice() {
            if resolved.contains(anchor.id.as_str()) {
                continue;
            }
            features.push(format!(
                "Gasket support on region {:?} (its placement resolves when the feature is linked)",
                anchor.region_id
            ));
        }
        // Magnetic rails, like gasket supports, are stated from Core's resolved run
        // geometry; a rail that does not resolve yet is named by its perimeter anchor.
        let resolved_rails: std::collections::BTreeSet<&str> = inputs
            .magnetic_rails
            .iter()
            .map(|rail| rail.id.as_str())
            .collect();
        for rail in &inputs.magnetic_rails {
            features.push(describe_rail(rail));
        }
        for anchor in configuration.magnetic_rails.as_deref().unwrap_or_default() {
            if anchor.suppressed || resolved_rails.contains(anchor.id.as_str()) {
                continue;
            }
            features.push(describe_value(
                MechanicalFeatureKind::MagneticRail,
                &MechanicalFeatureValue::MagneticRail {
                    rail: anchor.clone(),
                },
            ));
        }
        // Core's accepted mechanical findings for this half, recomputed against the
        // projected state; the panel does not invent or filter findings itself.
        let findings = inputs
            .findings
            .iter()
            .map(|finding| format!("{:?}: {}", finding.severity, finding.message))
            .collect();
        previews.push(MechanicalLinkMemberPreview {
            instance_id: instance_id.clone(),
            features,
            findings,
        });
    }
    Ok(MechanicalLinkPreview { members: previews })
}

/// A read-only projection of a reviewed link's complete result, owned by the mount.
///
/// The mount captures the accepted document, its accepted contours and the normalized
/// mounting-hole template, then applies the reviewed typed edit through a disposable
/// Core engine and reads the result back through Core's effective-input path. The
/// transient document never leaves the closure: it is never submitted to Session, never
/// carried in a payload and never given ownership of accepted state. Calling the port
/// is pure with respect to the accepted document.
/// The projection function a mount supplies to the review.
pub type LinkProjection = dyn Fn(&MechanicalChange) -> Result<MechanicalLinkPreview, String>;

#[derive(Clone)]
pub struct MechanicalPairProjectionPort(pub Rc<LinkProjection>);

impl PartialEq for MechanicalPairProjectionPort {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

/// The typed link a review actually shows, from its own choices.
///
/// This is the one place the reviewed choices become a payload: the map (derived or
/// entered), which half supplies construction, and which half supplies each matched
/// feature. `None` means the review has no map yet, so there is nothing to project or
/// submit. Nothing here computes geometry; it only names what the user chose.
pub fn reviewed_link_change(
    option: &MechanicalPairLinkOption,
    mapping: Option<Pose2>,
    construction_from_other: bool,
    sources: &std::collections::BTreeMap<String, String>,
) -> Option<MechanicalChange> {
    let mapping = mapping.or(option.derived_mapping)?;
    let construction_source = if construction_from_other {
        option.other_instance_id.clone()
    } else {
        option.instance_id.clone()
    };
    let correspondences = option
        .matched
        .iter()
        .map(|matched| MechanicalFeatureCorrespondence {
            kind: matched.kind,
            first_feature_id: matched.first_feature_id.clone(),
            second_feature_id: matched.second_feature_id.clone(),
            source_instance_id: Some(
                sources
                    .get(&matched.first_feature_id)
                    .cloned()
                    .unwrap_or_else(|| matched.source_instance_id.clone()),
            ),
        })
        .collect();
    Some(MechanicalChange::Pair(PairChange::Link {
        pair_id: option.pair_id.clone(),
        members: [option.instance_id.clone(), option.other_instance_id.clone()],
        mapping,
        construction_source,
        correspondences,
    }))
}

/// A short description of the durable-id matches a reviewed link would consolidate.
fn matched_features(correspondences: &[MechanicalFeatureCorrespondence]) -> String {
    if correspondences.is_empty() {
        return "No shared mechanical features yet.".to_owned();
    }
    correspondences
        .iter()
        .map(|correspondence| {
            format!(
                "{} {}",
                feature_label(correspondence.kind),
                correspondence.first_feature_id
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// What a rejoin would take from `source_instance_id`, for the review preview.
///
/// The source half's visible geometry is read through Core's effective-input path, so
/// the preview describes exactly the value the rejoin will install rather than a
/// second copy of Core's linked-value rules.
fn rejoin_preview(
    inputs: &dyn Fn(&str) -> Option<Rc<MechanicalInputs>>,
    feature: &MechanicalFeature,
    source_instance_id: &str,
) -> Option<String> {
    let source = features::feature_member(feature, source_instance_id)?;
    if source.state == MechanicalFeatureState::Omitted {
        return None;
    }
    let inputs = inputs(source_instance_id)?;
    // A gasket support's reviewed geometry is its resolved placement, not the authored
    // fraction it is anchored at; a support that is not resolved yet still names its
    // feature rather than inventing a placement.
    if feature.kind == MechanicalFeatureKind::GasketSupport
        && let Some(support) = inputs
            .gasket_supports
            .iter()
            .find(|support| support.id == source.feature_id)
    {
        let mut description = format!(
            "{:?} at ({:?}, {:?}) · {:?} × {:?} mm",
            feature_label(feature.kind),
            support.at.x,
            support.at.y,
            support.length,
            support.width
        );
        if let Some(error) = support.fit_error.as_deref() {
            description.push_str(&format!(" · does not fit: {error}"));
        }
        return Some(description);
    }
    // A magnetic rail's reviewed geometry is its resolved straight-run segment; an
    // unresolved rail falls back to its authored perimeter anchor below.
    if feature.kind == MechanicalFeatureKind::MagneticRail
        && let Some(rail) = inputs
            .magnetic_rails
            .iter()
            .find(|rail| rail.id == source.feature_id)
    {
        return Some(describe_rail(rail));
    }
    configuration_feature(&inputs.configuration, feature.kind, &source.feature_id)
        .map(|value| describe_value(feature.kind, &value))
}

/// A resolved magnetic rail: where its run lands, how long it is and its anchor.
fn describe_rail(rail: &boardstudio_model::model::ResolvedMagneticRail) -> String {
    format!(
        "{} at ({:.1}, {:.1}) · {:.1} mm at {:.3} along its region",
        feature_label(MechanicalFeatureKind::MagneticRail),
        rail.at.x,
        rail.at.y,
        rail.length,
        rail.anchor
    )
}

/// A short human-readable description of the geometry a feature carries.
fn uncached_member_inputs(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    id: &str,
) -> Option<Rc<MechanicalInputs>> {
    effective_inputs(
        document,
        board_contours,
        &MechanicalTarget::Instance {
            instance_id: id.into(),
        },
    )
    .ok()
    .map(Rc::new)
}

fn describe_value(kind: MechanicalFeatureKind, value: &MechanicalFeatureValue) -> String {
    let label = feature_label(kind);
    match value {
        MechanicalFeatureValue::Mount { mount } => {
            format!("{label} at ({:?}, {:?})", mount.at.x, mount.at.y)
        }
        MechanicalFeatureValue::ClosureMount { closure } => {
            format!(
                "{label} at ({:?}, {:?})",
                closure.mount.at.x, closure.mount.at.y
            )
        }
        MechanicalFeatureValue::Opening { opening } => {
            format!("{label} with {} vertices", opening.vertices.len())
        }
        MechanicalFeatureValue::GasketSupport { anchor } => {
            format!("{label} at {:?} along its region", anchor.anchor)
        }
        MechanicalFeatureValue::MagneticRail { rail } => match rail.length {
            Some(length) => format!(
                "{label} at {:?} along its region · {length:.1} mm",
                rail.anchor
            ),
            None => format!("{label} at {:?} along its region", rail.anchor),
        },
    }
}

/// The display name of one linked feature kind.
pub fn feature_label(kind: MechanicalFeatureKind) -> &'static str {
    match kind {
        MechanicalFeatureKind::Mount => "Mount",
        MechanicalFeatureKind::ClosureMount => "Closure mount",
        MechanicalFeatureKind::Opening => "Opening",
        MechanicalFeatureKind::GasketSupport => "Gasket support",
        MechanicalFeatureKind::MagneticRail => "Magnetic rail",
    }
}

/// The linked feature that owns one half's durable member feature id.
fn located_feature<'a>(
    pair: &'a MechanicalMirrorPair,
    instance_id: &str,
    feature_id: &str,
) -> Option<&'a MechanicalFeature> {
    pair.features.iter().find(|feature| {
        features::feature_member(feature, instance_id)
            .is_some_and(|member| member.feature_id == feature_id)
    })
}

/// One feature of a half's effective configuration, by its durable id.
fn configuration_feature(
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
            .active_closure_mounts()
            .find(|entry| entry.mount.id == feature_id)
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
            .find(|support| support.id == feature_id)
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

#[cfg(test)]
mod tests;

/// Magnetic rail rows reach the same Linked / Local / Omitted / Rejoin surface as the
/// other linked feature kinds.
#[cfg(test)]
mod magnetic_rail_tests {
    use super::*;
    use boardstudio_model::model::{
        Board, GasketPlacement, HardwareConfiguration, HardwareTopology, HardwareTransport,
        MagneticRailAnchor, MechanicalConstructionOwnership, PhysicalBoardInstance,
    };
    use serde_json::json;

    fn configuration(rails: Vec<MagneticRailAnchor>) -> MechanicalConfiguration {
        let mut configuration: MechanicalConfiguration = serde_json::from_value(json!({
            "boardId": "board", "method":"printed",
            "architecture": {"kind":"tray", "profile":"recessed", "rimHeightMm":null},
            "plateThickness":1.5, "plateFoamThickness":3.0, "pcbThickness":1.6,
            "bottomFoamThickness":2.0, "bottomThickness":3.0,
            "plateToPcb":3.5, "wallThickness":2.0, "clearance":0.3,
            "mounts":[], "closureMounts":[], "profiles":[]
        }))
        .unwrap();
        configuration.magnetic_rails = Some(rails);
        configuration
    }

    fn rail(id: &str, anchor: f64, length: f64) -> MagneticRailAnchor {
        MagneticRailAnchor {
            id: id.into(),
            region_id: "region-1".into(),
            outline_key: "outline-1".into(),
            anchor,
            length: Some(length),
            placement: Some(GasketPlacement::Generated),
            unlinked: false,
            suppressed: false,
        }
    }

    fn instance(id: &str, configuration: MechanicalConfiguration) -> PhysicalBoardInstance {
        PhysicalBoardInstance {
            id: id.into(),
            name: id.into(),
            board_id: "board".into(),
            half: id.into(),
            role: "custom-role".into(),
            flipped: false,
            controller_part_id: None,
            mechanical: Some(configuration),
            construction_ownership: MechanicalConstructionOwnership::Pair,
            mechanical_disabled: false,
            mechanical_identity_reservation: None,
        }
    }

    fn rail_feature(
        id: &str,
        anchor: f64,
        left: MechanicalFeatureState,
        right: MechanicalFeatureState,
    ) -> MechanicalFeature {
        MechanicalFeature {
            id: id.into(),
            kind: MechanicalFeatureKind::MagneticRail,
            author: "left".into(),
            value: MechanicalFeatureValue::MagneticRail {
                rail: rail(&format!("{id}-left"), anchor, 24.0),
            },
            members: vec![
                MechanicalFeatureMember {
                    instance_id: "left".into(),
                    feature_id: format!("{id}-left"),
                    state: left,
                },
                MechanicalFeatureMember {
                    instance_id: "right".into(),
                    feature_id: format!("{id}-right"),
                    state: right,
                },
            ],
        }
    }

    /// A local rail on the left half and an omitted one, both linked on the right.
    fn document() -> ProjectDoc {
        let mut doc = ProjectDoc::empty("doc", "Fixture");
        doc.boards.push(Board {
            id: "board".into(),
            name: "Board".into(),
            outline_ids: vec![],
            part_ids: vec![],
            net_ids: vec![],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        });
        let left = configuration(vec![rail("rail-1-left", 0.25, 24.0)]);
        let right = configuration(vec![
            rail("rail-1-right", 0.40, 30.0),
            rail("rail-2-right", 0.60, 20.0),
        ]);
        let pair = MechanicalMirrorPair {
            id: "pair-1".into(),
            members: ["left".into(), "right".into()],
            mapping: Pose2 {
                at: Vec2 { x: 0.0, y: 0.0 },
                rotation: 0.0,
            },
            construction: features::pair_construction(&left),
            construction_source: "left".into(),
            halves: None,
            features: vec![
                rail_feature(
                    "rail-1",
                    0.25,
                    MechanicalFeatureState::Local,
                    MechanicalFeatureState::Linked,
                ),
                rail_feature(
                    "rail-2",
                    0.60,
                    MechanicalFeatureState::Omitted,
                    MechanicalFeatureState::Linked,
                ),
            ],
        };
        doc.hardware = Some(HardwareConfiguration {
            topology: HardwareTopology::Split,
            transport: HardwareTransport::None,
            instances: vec![instance("left", left), instance("right", right)],
            boards: vec![],
            pairs: vec![pair],
        });
        doc
    }

    #[test]
    fn rail_rows_report_state_geometry_and_rejoin_fingerprint() {
        let doc = document();
        let projection = pair_projection(&doc, &[], "left").expect("the half belongs to a pair");
        let rows: Vec<_> = projection
            .features
            .iter()
            .map(|row| (row.feature_id.as_str(), row.kind, row.state))
            .collect();
        assert_eq!(
            rows,
            vec![
                (
                    "rail-1-left",
                    MechanicalFeatureKind::MagneticRail,
                    MechanicalFeatureState::Local
                ),
                (
                    "rail-2-left",
                    MechanicalFeatureKind::MagneticRail,
                    MechanicalFeatureState::Omitted
                ),
            ]
        );
        let local = &projection.features[0];
        assert_eq!(local.counterpart_feature_id, "rail-1-right");
        let own = local
            .own_geometry
            .as_deref()
            .expect("a local rail has geometry");
        assert!(own.starts_with("Magnetic rail"), "{own}");
        assert!(
            local.rejoin_fingerprint.is_some(),
            "a rail row carries the reviewed rejoin fingerprint"
        );
        let omitted = &projection.features[1];
        assert_eq!(omitted.own_geometry, None, "an omitted rail has none");
        assert!(omitted.rejoin_fingerprint.is_some());
    }

    #[test]
    fn rail_rejoin_fingerprint_tracks_the_authored_rail_value() {
        let doc = document();
        let rejoin = MechanicalChange::Pair(PairChange::RejoinFeatureMember {
            feature_id: "rail-1-left".into(),
            instance_id: "left".into(),
            source_instance_id: "right".into(),
        });
        let before = reviewed_fingerprint(&doc, &[], &rejoin).expect("fingerprint");
        assert!(before.contains("MagneticRail"), "{before}");
        assert_eq!(
            reviewed_fingerprint(&doc, &[], &rejoin).as_deref(),
            Ok(before.as_str()),
            "the fingerprint is stable for unchanged inputs"
        );
        let mut moved = doc.clone();
        moved.hardware.as_mut().unwrap().pairs[0].features[0].value =
            MechanicalFeatureValue::MagneticRail {
                rail: rail("rail-1-left", 0.30, 24.0),
            };
        let after = reviewed_fingerprint(&moved, &[], &rejoin).expect("fingerprint");
        assert_ne!(before, after, "moving the authored rail retires the review");
    }

    #[test]
    fn rail_values_describe_anchor_and_length() {
        assert_eq!(
            describe_value(
                MechanicalFeatureKind::MagneticRail,
                &MechanicalFeatureValue::MagneticRail {
                    rail: rail("r", 0.25, 24.0)
                },
            ),
            "Magnetic rail at 0.25 along its region · 24.0 mm"
        );
    }

    #[test]
    fn pair_panel_excludes_foreign_closure_mounts() {
        let mut doc = document();
        let foreign_screw = boardstudio_model::model::ClosureMount::new(
            boardstudio_model::model::ClosureMountKind::GasketScrew,
            boardstudio_model::model::Mount {
                id: "closure:outline-0:0".into(),
                at: boardstudio_model::model::Vec2 { x: 12.0, y: 14.0 },
                kind: boardstudio_model::model::MountKind::Boss,
                hole_diameter: 2.2,
                boss_diameter: Some(4.5),
                height: Some(3.0),
            },
        );
        let hardware = doc.hardware.as_mut().unwrap();
        let rails_arch = boardstudio_model::model::EnclosureArchitecture::Gasket {
            style: boardstudio_model::model::GasketStyle::PoronStrip,
            carrier: boardstudio_model::model::GasketCarrier::Plate,
            plate_mode: boardstudio_model::model::PlateMode::Plated,
            compression: boardstudio_model::model::GasketCompressionSpec::poron_default(),
            closure: boardstudio_model::model::CaseClosureSpec::default_magnetic_rails(),
            tuning: Default::default(),
            pad: Default::default(),
            two_piece: None,
        };
        for inst in &mut hardware.instances {
            if let Some(mech) = inst.mechanical.as_mut() {
                mech.architecture = rails_arch.clone();
                mech.closure_mounts = Some(vec![foreign_screw.clone()]);
            }
        }
        let left_cfg = hardware.instances[0].mechanical.as_ref().unwrap();
        assert!(
            configuration_feature(
                left_cfg,
                MechanicalFeatureKind::ClosureMount,
                &foreign_screw.mount.id,
            )
            .is_none(),
            "foreign closure mount under MagneticRails must be excluded from pair feature lookup"
        );

        // Also verify link_preview omits foreign closure rows for both halves.
        let mut unlinked = doc.clone();
        unlinked.hardware.as_mut().unwrap().pairs.clear();
        for inst in &mut unlinked.hardware.as_mut().unwrap().instances {
            inst.construction_ownership =
                boardstudio_model::model::MechanicalConstructionOwnership::Local;
        }
        let change = MechanicalChange::Pair(PairChange::Link {
            pair_id: "pair-1".into(),
            members: ["left".into(), "right".into()],
            mapping: boardstudio_model::model::Pose2 {
                at: boardstudio_model::model::Vec2::default(),
                rotation: 0.0,
            },
            construction_source: "left".into(),
            correspondences: Vec::new(),
        });
        let preview = link_preview(&unlinked, &[], &change, None).expect("link preview");
        for half in &preview.members {
            assert!(
                half.features.iter().all(|row| !row.contains("Closure")),
                "link_preview must exclude foreign closure mounts, got: {:?}",
                half.features
            );
        }
    }
}
