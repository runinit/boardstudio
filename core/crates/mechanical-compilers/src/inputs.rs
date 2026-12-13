//! Mechanical inputs resolution bound to the full enclosure resolver for pair-linked
//! gasket supports and magnetic rails.
pub use boardstudio_core_mechanical_base::mechanical::inputs::*;
use boardstudio_model::mechanical::change::MechanicalTarget;
use boardstudio_model::model::{
    BoardContours, Contour, HardwareConfiguration, MechanicalAssembly, MechanicalConfiguration,
    MechanicalFeatureKind, MechanicalFeatureState, MechanicalFeatureValue, MechanicalGasketSupport,
    MechanicalMirrorPair, Pose2, ProjectDoc, ResolvedMagneticRail, Vec2,
};
use std::collections::BTreeMap;

/// Reflected geometry of a pair-linked suppressed magnetic rail in the
/// destination half's Case frame.
#[derive(Clone, Debug, PartialEq)]
pub struct SuppressedPairMagneticRail {
    pub id: String,
    pub at: Vec2,
    pub tangent: Vec2,
    pub normal: Vec2,
    pub length: Option<f64>,
}

/// Pair-linked gasket supports and magnetic rails resolved together from a
/// single cached author resolve per distinct author half.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ResolvedPairGasketFeatures {
    pub gasket_supports: Vec<MechanicalGasketSupport>,
    pub magnetic_rails: Vec<ResolvedMagneticRail>,
    pub suppressed_magnetic_rails: Vec<SuppressedPairMagneticRail>,
    /// Linked magnetic rail member IDs authored by another half in the pair.
    /// Derived halves skip these IDs if the author half could not reflect them
    /// instead of resolving the raw un-mirrored author anchor.
    pub remote_linked_rail_ids: Vec<String>,
}

/// For a member of an explicit mechanical pair the visible mounts, closure mounts and
/// authored openings are derived from the pair's single authored values here, so a
/// linked feature is never stored as a second writable copy on the member.
/// `board_contours` is the accepted outline projection this read is based on.
pub fn effective_inputs(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
) -> Result<MechanicalInputs, String> {
    effective_inputs_inner(document, board_contours, target, true)
}

/// The settings read includes generated details. Assembly projection resolves them
/// during construction, which also keeps pair-linked gasket reads from recursing.
pub fn effective_inputs_inner(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
    resolve_generated: bool,
) -> Result<MechanicalInputs, String> {
    let mut inputs = effective_inputs_base(document, board_contours, target, resolve_generated)?;
    if resolve_generated && matches!(target, MechanicalTarget::Instance { .. }) {
        let pair_features =
            resolved_pair_gasket_features(document, board_contours, target, &inputs.configuration)?;
        inputs.gasket_supports = pair_features.gasket_supports;
        inputs.magnetic_rails = pair_features.magnetic_rails;
    }
    Ok(inputs)
}

struct PairResolveScope<'a> {
    hardware: &'a HardwareConfiguration,
    pair: &'a MechanicalMirrorPair,
    instance_id: &'a str,
    destination: Vec<Contour>,
}

fn pair_resolve_scope<'a>(
    document: &'a ProjectDoc,
    board_contours: &'a [BoardContours],
    target: &'a MechanicalTarget,
    configuration: &MechanicalConfiguration,
) -> Option<PairResolveScope<'a>> {
    let MechanicalTarget::Instance { instance_id } = target else {
        return None;
    };
    let hardware = document.hardware.as_ref()?;
    let pair = owning_pair(hardware, instance_id)?;
    if !pair.features.iter().any(|feature| {
        matches!(
            feature.kind,
            MechanicalFeatureKind::GasketSupport | MechanicalFeatureKind::MagneticRail
        )
    }) {
        return None;
    }
    let instance = hardware
        .instances
        .iter()
        .find(|instance| instance.id == *instance_id)?;
    // Supports and perimeter magnetic rails sit on the case's expanded perimeter,
    // not on the bare board outline, so association allows for wall and clearance.
    let destination = match crate::mechanical::types::expanded_outline(
        &destination_contours(board_contours, instance),
        configuration.clearance.max(0.0) + configuration.wall_thickness.max(0.0),
        document.revision,
    ) {
        Ok(expanded) => expanded,
        Err(_) => destination_contours(board_contours, instance),
    };
    Some(PairResolveScope {
        hardware,
        pair,
        instance_id,
        destination,
    })
}

fn pair_author_mapping(pair: &MechanicalMirrorPair, author_id: &str) -> Pose2 {
    if pair
        .members
        .first()
        .is_some_and(|first| *first == author_id)
    {
        pair.mapping
    } else {
        crate::mechanical::features::inverse_pose(pair.mapping)
    }
}

fn prepare_author_context(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    author_id: &str,
) -> Result<Option<(ProjectDoc, Vec<Contour>)>, String> {
    let projected = boardstudio_core_kernel::outline_edit::resolved_doc(document);
    let document = projected.as_ref();
    let author_target = MechanicalTarget::Instance {
        instance_id: author_id.to_owned(),
    };
    // The author's configuration is read without the gasket projection so resolving its
    // own support or rail cannot recurse through this path.
    let configuration =
        effective_inputs_base(document, board_contours, &author_target, false)?.configuration;
    let Some(hardware) = document.hardware.as_ref() else {
        return Ok(None);
    };
    let Some(author) = hardware
        .instances
        .iter()
        .find(|instance| instance.id == author_id)
    else {
        return Ok(None);
    };
    let mut author_document = document.clone();
    author_document.physical_instance_id = Some(author_id.to_owned());
    author_document.mechanical = Some(configuration);
    // The author's own anchor is already projected into that configuration, so the
    // recursive resolve must not reflect any pair-linked gasket support or magnetic
    // rail itself: that would re-enter this path and could not terminate.
    if let Some(hardware) = author_document.hardware.as_mut() {
        for pair in hardware.pairs.iter_mut() {
            pair.features.retain(|feature| {
                !matches!(
                    feature.kind,
                    MechanicalFeatureKind::GasketSupport | MechanicalFeatureKind::MagneticRail
                )
            });
        }
    }
    if author.flipped {
        mirror_document_parts(&mut author_document, document, &author.board_id);
        for reference in &mut author_document.board_references {
            if reference.board_id == author.board_id {
                reference.enabled = false;
            }
        }
    }
    let mut contours = resolved_board_contours(document, board_contours, &author.board_id);
    if author.flipped {
        contours = mirror_contours(contours);
    }
    Ok(Some((author_document, contours)))
}

/// Pair-linked gasket supports and magnetic rails resolved once per distinct author half and reflected here.
pub fn resolved_pair_gasket_features(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
    configuration: &MechanicalConfiguration,
) -> Result<ResolvedPairGasketFeatures, String> {
    let Some(scope) = pair_resolve_scope(document, board_contours, target, configuration) else {
        return Ok(ResolvedPairGasketFeatures::default());
    };
    let _ = scope.hardware;
    let mut resolved = ResolvedPairGasketFeatures::default();
    let mut author_assemblies: BTreeMap<&str, Option<MechanicalAssembly>> = BTreeMap::new();
    for feature in &scope.pair.features {
        if !matches!(
            feature.kind,
            MechanicalFeatureKind::GasketSupport | MechanicalFeatureKind::MagneticRail
        ) {
            continue;
        }
        let Some(member) = feature
            .members
            .iter()
            .find(|member| member.instance_id == scope.instance_id)
        else {
            continue;
        };
        if member.state != MechanicalFeatureState::Linked {
            continue;
        }
        let is_author = feature.author == scope.instance_id;
        if feature.kind == MechanicalFeatureKind::MagneticRail && !is_author {
            resolved
                .remote_linked_rail_ids
                .push(member.feature_id.clone());
        }
        // A suppressed magnetic rail authored by this half is already handled
        // directly from its local anchor without a recursive author resolve.
        if let MechanicalFeatureValue::MagneticRail { rail: anchor } = &feature.value
            && anchor.suppressed
        {
            if is_author {
                continue;
            }
            let author_assembly = match author_assemblies.entry(feature.author.as_str()) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => entry.insert(
                    author_resolved_assembly(document, board_contours, &feature.author)?,
                ),
            };
            if let Some(assembly) = author_assembly.as_ref()
                && let Some(candidate) = crate::gasket::shared::on_tracks(
                    &assembly.gasket_tracks,
                    Some(&anchor.region_id),
                    anchor.anchor,
                )
            {
                let mapping = pair_author_mapping(scope.pair, &feature.author);
                resolved
                    .suppressed_magnetic_rails
                    .push(SuppressedPairMagneticRail {
                        id: member.feature_id.clone(),
                        at: boardstudio_model::mechanical::pair::forward(mapping, candidate.at),
                        tangent: boardstudio_model::mechanical::pair::forward_vector(
                            mapping,
                            candidate.tangent,
                        ),
                        normal: boardstudio_model::mechanical::pair::forward_vector(
                            mapping,
                            candidate.normal,
                        ),
                        length: anchor.length,
                    });
            }
            continue;
        }
        let author_assembly = match author_assemblies.entry(feature.author.as_str()) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => entry.insert(
                author_resolved_assembly(document, board_contours, &feature.author)?,
            ),
        };
        let Some(assembly) = author_assembly.as_ref() else {
            continue;
        };
        let Some(author_member) =
            crate::mechanical::features::feature_member(feature, &feature.author)
        else {
            continue;
        };
        match feature.kind {
            MechanicalFeatureKind::GasketSupport => {
                let Some(author_support) = assembly
                    .gasket_supports
                    .iter()
                    .find(|support| support.id == author_member.feature_id)
                else {
                    continue;
                };
                let mut support = if is_author {
                    author_support.clone()
                } else {
                    crate::mechanical::features::mirror_support(
                        pair_author_mapping(scope.pair, &feature.author),
                        author_support,
                    )
                };
                support.id.clone_from(&member.feature_id);
                support.pair_id = Some(feature.id.clone());
                support.mirror_axis = None;
                if !scope.destination.is_empty()
                    && !crate::geometry2d::inside_outline(support.at, &scope.destination)
                {
                    support.fit_error = Some(
                        "The reflected gasket support does not associate with this half's board outline."
                            .into(),
                    );
                }
                resolved.gasket_supports.push(support);
            }
            MechanicalFeatureKind::MagneticRail => {
                let Some(author_rail) = assembly
                    .magnetic_rails
                    .iter()
                    .find(|rail| rail.id == author_member.feature_id)
                else {
                    continue;
                };
                let mut rail = if is_author {
                    author_rail.clone()
                } else {
                    crate::mechanical::features::mirror_rail(
                        pair_author_mapping(scope.pair, &feature.author),
                        author_rail,
                    )
                };
                rail.id.clone_from(&member.feature_id);
                rail.pair_id = Some(feature.id.clone());
                rail.mirror_axis = None;
                if !scope.destination.is_empty()
                    && !crate::geometry2d::inside_outline(rail.at, &scope.destination)
                {
                    rail.fit_error = Some(
                        "The reflected magnetic rail does not associate with this half's board outline."
                            .into(),
                    );
                }
                resolved.magnetic_rails.push(rail);
            }
            _ => {}
        }
    }
    Ok(resolved)
}

/// Pair-linked gasket supports resolved on their author's contours and reflected here.
pub fn resolved_pair_gasket_supports(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
    configuration: &MechanicalConfiguration,
) -> Result<Vec<MechanicalGasketSupport>, String> {
    Ok(
        resolved_pair_gasket_features(document, board_contours, target, configuration)?
            .gasket_supports,
    )
}

/// Pair-linked magnetic rails resolved on their author's contours and reflected here.
pub fn resolved_pair_magnetic_rails(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
    configuration: &MechanicalConfiguration,
) -> Result<Vec<ResolvedMagneticRail>, String> {
    Ok(
        resolved_pair_gasket_features(document, board_contours, target, configuration)?
            .magnetic_rails,
    )
}

/// Resolve the author half's full mechanical assembly once in its accepted coordinate frame.
pub fn author_resolved_assembly(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    author_id: &str,
) -> Result<Option<MechanicalAssembly>, String> {
    let Some((author_document, contours)) =
        prepare_author_context(document, board_contours, author_id)?
    else {
        return Ok(None);
    };
    AUTHOR_GASKET_RESOLVES.with(|count| count.set(count.get() + 1));
    Ok(Some(crate::resolve::resolve(&author_document, &contours)))
}

/// Resolve all supports once in the author's accepted coordinate frame.
pub fn author_resolved_gasket_assembly(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    author_id: &str,
) -> Result<Vec<MechanicalGasketSupport>, String> {
    Ok(
        author_resolved_assembly(document, board_contours, author_id)?
            .map(|assembly| assembly.gasket_supports)
            .unwrap_or_default(),
    )
}

thread_local! {
    static AUTHOR_GASKET_RESOLVES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[doc(hidden)]
pub fn reset_author_gasket_resolves() {
    AUTHOR_GASKET_RESOLVES.with(|count| count.set(0));
}

#[doc(hidden)]
pub fn author_gasket_resolves() -> usize {
    AUTHOR_GASKET_RESOLVES.with(std::cell::Cell::get)
}
