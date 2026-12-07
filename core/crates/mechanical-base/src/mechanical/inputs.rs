//! Core effective mechanical inputs.
//!
//! The single read path that resolves the configuration a board or physical half
//! actually uses: canonical settings, the legacy shared overlay with
//! first-instance fallback, instance settings, board thickness, wireless battery
//! defaults and flipped-instance handling. Apply, evaluation, findings and
//! presentation all reuse it. Filled in by the effective-inputs slice.
use crate::geometry::board_contours;
use crate::model::*;
use std::collections::BTreeMap;

use boardstudio_model::mechanical::change::MechanicalTarget;

mod synthesis;
pub use contours::mirror_contours;
use contours::{board_contours_for, declared_contours};
pub use synthesis::{
    battery_omitted_finding, case_contours, fallback_case_contours, fallback_contour_finding,
    wants_wireless_battery,
};

mod contours;
mod pair_findings;
pub use pair_findings::destination_contours;
pub use pair_findings::pair_findings;
use pair_findings::scoped_pair_findings;

/// The resolved mechanical configuration a target actually uses.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MechanicalInputs {
    pub board_id: String,
    pub configuration: MechanicalConfiguration,
    pub automatic: bool,
    /// The target board's effective parts, mirrored in X and side-swapped for a
    /// flipped physical half, so a resolver reads the same geometry the scene carried.
    pub parts: Vec<Part>,
    /// The accepted board contours or temporary Case contours, mirrored in X for
    /// a flipped physical half.
    pub board_contours: Vec<Contour>,
    /// Mechanical findings recomputed from accepted state that concern this target.
    /// The geometry they name is retained as placed; an affected assembly's output is
    /// what blocks, and unrelated boards are unaffected.
    pub findings: Vec<Finding>,
    /// Pair-linked gasket supports as this target sees them: each one resolved through
    /// the gasket resolver against its *author's* accepted contours and then reflected
    /// into this target's frame (placement, tangent and normal), never re-resolved from
    /// the author's perimeter fraction. `fit_error` is set when the reflected placement
    /// is not associated with this half's accepted outline; the intended placement is
    /// still reported, never snapped or moved.
    pub gasket_supports: Vec<MechanicalGasketSupport>,
    /// Pair-linked magnetic rails as this target sees them: each one resolved through
    /// the gasket resolver against its *author's* accepted contours and then reflected
    /// into this target's frame, never re-resolved from the author's perimeter fraction.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub magnetic_rails: Vec<ResolvedMagneticRail>,
}

impl MechanicalInputs {
    /// Whether this target's own accepted findings leave its Case output clear.
    ///
    /// The findings are already scoped to this target, so a Case-scope error here is this
    /// target's own problem; a conflict that names only a sibling half of the same board
    /// is not included. Adapters ask this instead of re-implementing the filter.
    pub fn case_findings_are_clear(&self) -> bool {
        !self.findings.iter().any(|finding| {
            matches!(finding.severity, Severity::Error) && matches!(finding.scope, Scope::Case)
        })
    }
}

/// Resolves the effective mechanical configuration for a board or physical half.
///
/// Boards and physical instances with usable geometry can resolve in Auto mode.
/// Disabled or empty targets without a stored construction have no effective inputs.
///
/// Callback resolving an author half's mechanical assembly without introducing a
/// `mechanical-base -> mechanical-compilers` dependency cycle.
pub type ResolveAuthorAssembly<'a> = &'a dyn Fn(&ProjectDoc, &[Contour]) -> MechanicalAssembly;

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

/// The settings read includes generated details when `resolve_generated` is `Some`.
/// Assembly projection passes `None` during construction, which also keeps
/// pair-linked gasket reads from recursing.
pub fn effective_inputs_inner(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
    resolve_generated: Option<ResolveAuthorAssembly<'_>>,
) -> Result<MechanicalInputs, String> {
    let (board_id, instance) = super::types::resolve_target(document, target)?;
    let thickness = board_thickness(document, &board_id)?;
    let flipped = instance.is_some_and(|instance| instance.flipped);
    let (contours, fallback) = case_contours(document, board_contours, &board_id);
    let stored = match instance {
        Some(instance) => {
            let hardware = document
                .hardware
                .as_ref()
                .ok_or("Physical hardware is unavailable")?;
            let inherits_legacy = instance.construction_ownership
                == MechanicalConstructionOwnership::Legacy
                && shared_source(hardware).is_some();
            if instance.mechanical.is_some()
                || (inherits_legacy
                    && !instance.mechanical_disabled
                    && !document.mechanical_disabled)
            {
                let configuration = resolve_instance_configuration(hardware, instance, thickness)?;
                Some(project_linked_features(hardware, instance, configuration)?)
            } else {
                None
            }
        }
        None => document
            .mechanical
            .as_ref()
            .filter(|configuration| configuration.board_id == board_id)
            .cloned(),
    };
    let disabled = document.mechanical_disabled
        || instance.is_some_and(|instance| instance.mechanical_disabled);
    let automatic = stored.is_none();
    let configuration = match stored {
        Some(configuration) => configuration,
        None if !disabled
            && (instance.is_none() || contours.iter().any(|contour| !contour.hole)) =>
        {
            super::profiles::default_configuration(document, &board_id)?
        }
        None => {
            return Err(format!(
                "Board {board_id:?} has no effective mechanical configuration"
            ));
        }
    };
    let contours = if flipped {
        mirror_contours(contours)
    } else {
        contours
    };
    let mut findings = scoped_pair_findings(document, board_contours, target);
    if fallback {
        findings.push(fallback_contour_finding(&board_id));
    }
    let mut configuration = defaults_for_board(document, configuration, &board_id);
    if resolve_generated.is_some()
        && wants_wireless_battery(document)
        && configuration.battery.is_none()
    {
        preview_battery(
            document,
            &mut configuration,
            &contours,
            flipped,
            instance.map(|instance| instance.id.as_str()),
        );
        if configuration.battery.is_none() {
            findings.push(battery_omitted_finding(&board_id));
        }
    }
    let pair_features = if let Some(resolve_author) = resolve_generated
        && instance.is_some()
    {
        resolved_pair_gasket_features_with(
            document,
            board_contours,
            target,
            &configuration,
            resolve_author,
        )?
    } else {
        ResolvedPairGasketFeatures::default()
    };
    Ok(MechanicalInputs {
        gasket_supports: pair_features.gasket_supports,
        magnetic_rails: pair_features.magnetic_rails,
        configuration,
        automatic,
        parts: effective_parts(document, &board_id, flipped),
        board_contours: contours,
        findings,
        board_id,
    })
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
    let destination = match super::types::expanded_outline(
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
        super::features::inverse_pose(pair.mapping)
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
        effective_inputs_inner(document, board_contours, &author_target, None)?.configuration;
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
    let mut contours = declared_contours(board_contours, &author.board_id);
    if contours.is_empty() {
        let (cache, _, _) = crate::geometry::outlines(document, None, &[]);
        contours = board_contours_for(document, &cache, &author.board_id);
    }
    if author.flipped {
        contours = mirror_contours(contours);
    }
    Ok(Some((author_document, contours)))
}

fn suppressed_rail_pose_on_tracks(
    tracks: &[MechanicalGasketTrack],
    region_id: &str,
    anchor: f64,
) -> Option<(Vec2, Vec2, Vec2)> {
    let track = tracks.iter().find(|track| {
        track.region_id == region_id
            && anchor >= track.start_anchor
            && anchor <= track.end_anchor
            && track.end_anchor > track.start_anchor
            && track.start != track.end
    })?;
    let t = (anchor - track.start_anchor) / (track.end_anchor - track.start_anchor);
    let delta = crate::geometry2d::sub(track.end, track.start);
    let length = crate::geometry2d::distance(track.start, track.end);
    let tangent = crate::geometry2d::scale(delta, 1.0 / length);
    let at = crate::geometry2d::add(track.start, crate::geometry2d::scale(delta, t));
    let normal = Vec2 {
        x: tangent.y,
        y: -tangent.x,
    };
    Some((at, tangent, normal))
}

/// Pair-linked gasket supports and magnetic rails resolved once per distinct author
/// half and reflected into this target's frame.
pub fn resolved_pair_gasket_features_with(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
    configuration: &MechanicalConfiguration,
    resolve_author: ResolveAuthorAssembly<'_>,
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
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(author_resolved_assembly_with(
                        document,
                        board_contours,
                        &feature.author,
                        resolve_author,
                    )?)
                }
            };
            if let Some(assembly) = author_assembly.as_ref()
                && let Some((at, tangent, normal)) = suppressed_rail_pose_on_tracks(
                    &assembly.gasket_tracks,
                    &anchor.region_id,
                    anchor.anchor,
                )
            {
                let mapping = pair_author_mapping(scope.pair, &feature.author);
                resolved
                    .suppressed_magnetic_rails
                    .push(SuppressedPairMagneticRail {
                        id: member.feature_id.clone(),
                        at: boardstudio_model::mechanical::pair::forward(mapping, at),
                        tangent: boardstudio_model::mechanical::pair::forward_vector(
                            mapping, tangent,
                        ),
                        normal: boardstudio_model::mechanical::pair::forward_vector(
                            mapping, normal,
                        ),
                        length: anchor.length,
                    });
            }
            continue;
        }
        let author_assembly = match author_assemblies.entry(feature.author.as_str()) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(author_resolved_assembly_with(
                    document,
                    board_contours,
                    &feature.author,
                    resolve_author,
                )?)
            }
        };
        let Some(assembly) = author_assembly.as_ref() else {
            continue;
        };
        let Some(author_member) = super::features::feature_member(feature, &feature.author) else {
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
                    super::features::mirror_support(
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
                    super::features::mirror_rail(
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
pub fn resolved_pair_gasket_supports_with(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
    configuration: &MechanicalConfiguration,
    resolve_author: ResolveAuthorAssembly<'_>,
) -> Result<Vec<MechanicalGasketSupport>, String> {
    Ok(resolved_pair_gasket_features_with(
        document,
        board_contours,
        target,
        configuration,
        resolve_author,
    )?
    .gasket_supports)
}

/// Pair-linked magnetic rails resolved on their author's contours and reflected here.
pub fn resolved_pair_magnetic_rails_with(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
    configuration: &MechanicalConfiguration,
    resolve_author: ResolveAuthorAssembly<'_>,
) -> Result<Vec<ResolvedMagneticRail>, String> {
    Ok(resolved_pair_gasket_features_with(
        document,
        board_contours,
        target,
        configuration,
        resolve_author,
    )?
    .magnetic_rails)
}

/// Checks the final linked pad against hardware owned by the destination member.
pub fn pair_support_conflict(
    document: &ProjectDoc,
    support: &MechanicalGasketSupport,
    pad: &[Vec2],
) -> Option<String> {
    let hardware = document.hardware.as_ref()?;
    let instance_id = document.physical_instance_id.as_ref()?;
    let instance = hardware
        .instances
        .iter()
        .find(|instance| &instance.id == instance_id)?;
    let pair = owning_pair(hardware, instance_id)?;
    let feature_id = support.pair_id.as_ref()?;
    let feature = pair
        .features
        .iter()
        .find(|feature| &feature.id == feature_id)?;
    pair_findings::local_conflict(&feature.value, instance, pair, Some(pad))
        .map(|other| format!("The linked gasket overlaps local feature {other}."))
}

/// Resolve the author half's full mechanical assembly once in its accepted coordinate frame.
pub fn author_resolved_assembly_with(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    author_id: &str,
    resolve_author: ResolveAuthorAssembly<'_>,
) -> Result<Option<MechanicalAssembly>, String> {
    let Some((author_document, contours)) =
        prepare_author_context(document, board_contours, author_id)?
    else {
        return Ok(None);
    };
    AUTHOR_GASKET_RESOLVES.with(|count| count.set(count.get() + 1));
    Ok(Some(resolve_author(&author_document, &contours)))
}

/// Resolve all supports once in the author's accepted coordinate frame.
pub fn author_resolved_gasket_assembly_with(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    author_id: &str,
    resolve_author: ResolveAuthorAssembly<'_>,
) -> Result<Vec<MechanicalGasketSupport>, String> {
    Ok(
        author_resolved_assembly_with(document, board_contours, author_id, resolve_author)?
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

/// The target board's effective parts, mirrored when the target half is flipped.
fn effective_parts(document: &ProjectDoc, board_id: &str, flipped: bool) -> Vec<Part> {
    let mut parts = document.parts.clone();
    if flipped {
        mirror_parts(&mut parts, document, board_id);
    }
    parts
}

/// Mirrors the selected board's parts into a flipped physical half's Case frame.
///
/// A part's `x` and rotation negate and its side swaps; its generator's `side`
/// parameter follows, so the resolver reads the same physical placement the accepted
/// scene carried. Parts owned by other boards are untouched.
pub fn mirror_parts(parts: &mut [Part], document: &ProjectDoc, board_id: &str) {
    let selected = document
        .boards
        .iter()
        .find(|board| board.id == board_id)
        .map(|board| {
            board
                .part_ids
                .iter()
                .collect::<std::collections::HashSet<_>>()
        })
        .unwrap_or_default();
    let poses = crate::matrix::layout::EvaluatedPartIndex::build(document);
    for part in parts {
        if !selected.contains(&part.id) {
            continue;
        }
        // Ticket 12: mirror from the evaluated board pose, so half-frame
        // parts land board-space on the flipped half.
        part.pose = poses.evaluated_part_pose(part);
        part.pose.at.x = -part.pose.at.x;
        part.pose.rotation = -part.pose.rotation;
        part.side = match part.side {
            Side::Front => Side::Back,
            Side::Back => Side::Front,
        };
        let parameters = part
            .generator_parameters
            .get_or_insert_with(Default::default);
        parameters.insert(
            "side".into(),
            serde_json::Value::String(if part.side == Side::Front { "F" } else { "B" }.into()),
        );
    }
}

/// Stores the reflected board-space pose in the effective document's part frame.
pub fn mirror_document_parts(effective: &mut ProjectDoc, source: &ProjectDoc, board_id: &str) {
    mirror_parts(&mut effective.parts, source, board_id);
    let Some(board) = source.boards.iter().find(|board| board.id == board_id) else {
        return;
    };
    let poses = crate::matrix::layout::EvaluatedPartIndex::build(source);
    for part in effective
        .parts
        .iter_mut()
        .filter(|part| board.part_ids.contains(&part.id))
    {
        // The anchor was evaluated before reflection. Independent parts still use
        // the half-frame interpretation when the assembly reads their poses.
        part.anchor = None;
        if let Some(offset) = poses.part_half_offset(&part.id) {
            part.pose.at = crate::geometry2d::sub(part.pose.at, offset);
        }
    }
}

pub fn project_linked_features(
    hardware: &HardwareConfiguration,
    instance: &PhysicalBoardInstance,
    mut configuration: MechanicalConfiguration,
) -> Result<MechanicalConfiguration, String> {
    let Some(pair) = owning_pair(hardware, &instance.id) else {
        return Ok(configuration);
    };
    for feature in &pair.features {
        let member = feature
            .members
            .iter()
            .find(|member| member.instance_id == instance.id);
        let Some(member) = member else {
            continue;
        };
        match member.state {
            MechanicalFeatureState::Linked => {
                // The authored half shows the stored value; the other half shows the
                // derived counterpart. Gasket support anchors keep their
                // author-contour fraction: reflecting the resolved placement is the
                // assembly resolver's job, not a reinterpretation here.
                let value = if feature.author == instance.id {
                    feature.value.clone()
                } else {
                    match super::features::counterpart(pair, feature, &feature.author)? {
                        Some(derived) => derived.value,
                        None => continue,
                    }
                };
                super::features::install_feature(
                    &mut configuration,
                    feature.kind,
                    &member.feature_id,
                    &value,
                )?;
            }
            MechanicalFeatureState::Local => {}
            MechanicalFeatureState::Omitted => {
                super::features::remove_feature(
                    &mut configuration,
                    feature.kind,
                    &member.feature_id,
                );
            }
        }
    }
    Ok(configuration)
}

fn board_thickness(document: &ProjectDoc, board_id: &str) -> Result<f64, String> {
    document
        .boards
        .iter()
        .find(|board| board.id == board_id)
        .map(|board| board.thickness)
        .ok_or_else(|| format!("physical instance board {board_id:?} is not in the document"))
}

/// The shared construction source: the explicit shared construction, or the
/// first instance that carries a configuration.
fn shared_source(hardware: &HardwareConfiguration) -> Option<&MechanicalConfiguration> {
    hardware.shared_construction.as_ref().or_else(|| {
        hardware
            .instances
            .iter()
            .find_map(|entry| entry.mechanical.as_ref())
    })
}

fn resolve_instance_configuration(
    hardware: &HardwareConfiguration,
    instance: &PhysicalBoardInstance,
    board_thickness: f64,
) -> Result<MechanicalConfiguration, String> {
    match instance.construction_ownership {
        MechanicalConstructionOwnership::Legacy => {
            legacy_configuration(hardware, instance, board_thickness)
        }
        MechanicalConstructionOwnership::Local => local_configuration(instance, board_thickness),
        MechanicalConstructionOwnership::Pair => match owning_pair(hardware, &instance.id) {
            Some(pair) => pair_configuration(instance, pair, board_thickness),
            None => local_configuration(instance, board_thickness),
        },
    }
}

fn local_configuration(
    instance: &PhysicalBoardInstance,
    board_thickness: f64,
) -> Result<MechanicalConfiguration, String> {
    let mut configuration = instance.mechanical.clone().ok_or_else(|| {
        format!(
            "physical instance {:?} has no local mechanical configuration",
            instance.id
        )
    })?;
    configuration.board_id = instance.board_id.clone();
    configuration.pcb_thickness = board_thickness;
    Ok(configuration)
}

fn legacy_configuration(
    hardware: &HardwareConfiguration,
    instance: &PhysicalBoardInstance,
    board_thickness: f64,
) -> Result<MechanicalConfiguration, String> {
    let common = shared_source(hardware);
    let mut configuration = instance
        .mechanical
        .clone()
        .or_else(|| common.cloned())
        .ok_or_else(|| {
            format!(
                "physical instance {:?} has no mechanical configuration or shared construction",
                instance.id
            )
        })?;
    if instance.mechanical.is_none() {
        configuration.openings = None;
        configuration.mounts.clear();
        configuration.closure_mounts = None;
        configuration.magnetic_rails = None;
        configuration.battery = None;
        configuration.battery_height = 0.0;
    }
    if let Some(common) = common {
        SharedEnclosureSpec::from_configuration(common).apply_to(&mut configuration);
        configuration.hardware = common.hardware.clone();
        configuration.critical_fits = common.critical_fits.clone();
        configuration.profiles = common.profiles.clone();
    }
    configuration.board_id = instance.board_id.clone();
    configuration.pcb_thickness = board_thickness;
    Ok(configuration)
}

fn pair_configuration(
    instance: &PhysicalBoardInstance,
    pair: &MechanicalMirrorPair,
    board_thickness: f64,
) -> Result<MechanicalConfiguration, String> {
    let mut configuration = instance.mechanical.clone().ok_or_else(|| {
        format!(
            "physical instance {:?} has no local mechanical configuration",
            instance.id
        )
    })?;
    pair.construction.apply_to(&mut configuration);
    configuration.board_id = instance.board_id.clone();
    configuration.pcb_thickness = board_thickness;
    Ok(configuration)
}

fn owning_pair<'a>(
    hardware: &'a HardwareConfiguration,
    instance_id: &str,
) -> Option<&'a MechanicalMirrorPair> {
    hardware
        .pairs
        .iter()
        .find(|pair| pair.members.iter().any(|member| member == instance_id))
}

/// Applies the defaults every effective configuration needs on top of its stored value.
///
/// Supplies battery height and supported wide-key stabilizer defaults.
pub fn apply_mechanical_defaults(
    document: &ProjectDoc,
    configuration: MechanicalConfiguration,
    board_id: &str,
    flipped: bool,
) -> MechanicalConfiguration {
    let mut configuration = defaults_for_board(document, configuration, board_id);
    if wants_wireless_battery(document) && configuration.battery.is_none() {
        let (contours, _) = case_contours(document, &[], board_id);
        let contours = if flipped {
            mirror_contours(contours)
        } else {
            contours
        };
        preview_battery(document, &mut configuration, &contours, flipped, None);
    }
    configuration
}

fn preview_battery(
    document: &ProjectDoc,
    configuration: &mut MechanicalConfiguration,
    contours: &[Contour],
    flipped: bool,
    instance_id: Option<&str>,
) {
    if let Some(battery) = placed_battery(
        document,
        configuration,
        contours,
        flipped,
        instance_id,
        None,
    ) {
        configuration.battery_height = battery.size.z;
        configuration.battery = Some(battery);
    }
}

/// The envelope a manual battery toggle adds to `target`.
///
/// It runs the same clear-underside search the automatic wireless battery uses, so
/// the new envelope lands inside the board outline away from keepouts. When nothing
/// fits, the reference envelope sits at the outline's center (the origin without an
/// outline) for the user to adjust, and resolution reports the conflict.
pub fn manual_battery(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
    configuration: &MechanicalConfiguration,
) -> Result<MechanicalBattery, String> {
    let contours = battery_search_contours(document, board_contours, target)?;
    if let Some(battery) = search_battery(document, target, configuration, &contours, None)? {
        return Ok(battery);
    }
    let at = if contours.iter().any(|contour| !contour.hole) {
        let (min, max) = crate::geometry2d::contour_bounds(&contours);
        Vec2 {
            x: (min.x + max.x) / 2.0,
            y: (min.y + max.y) / 2.0,
        }
    } else {
        Vec2 { x: 0.0, y: 0.0 }
    };
    Ok(MechanicalBattery {
        cable_width: Some(2.0),
        size: Vec3 {
            x: 30.0,
            y: 20.0,
            z: 6.0,
        },
        at,
        cable_exit: at,
        preset: None,
    })
}

/// The nearest clear spot for one battery size on `target`, or `None` when no
/// clear underside fits it. The configuration's own battery is ignored.
pub fn fit_battery(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
    configuration: &MechanicalConfiguration,
    fit: &super::placement::BatteryFit,
) -> Result<Option<MechanicalBattery>, String> {
    let contours = battery_search_contours(document, board_contours, target)?;
    search_battery(document, target, configuration, &contours, Some(fit))
}

/// The contours resolution validates the battery against, so the search and the
/// `battery-*` diagnostics read the same outline.
fn battery_search_contours(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
) -> Result<Vec<Contour>, String> {
    effective_document_with_contours(document, target, board_contours).map(|(_, contours)| contours)
}

fn search_battery(
    document: &ProjectDoc,
    target: &MechanicalTarget,
    configuration: &MechanicalConfiguration,
    contours: &[Contour],
    fit: Option<&super::placement::BatteryFit>,
) -> Result<Option<MechanicalBattery>, String> {
    let (_, instance) = super::types::resolve_target(document, target)?;
    // Mirrored halves' parts are derived, so the search must see them materialized.
    let resolved = boardstudio_core_kernel::outline_edit::resolved_doc(document);
    let mut probe = configuration.clone();
    probe.battery = None;
    probe.battery_height = 0.0;
    Ok(placed_battery(
        &resolved,
        &probe,
        contours,
        instance.is_some_and(|instance| instance.flipped),
        instance.map(|instance| instance.id.as_str()),
        fit,
    ))
}

fn placed_battery(
    document: &ProjectDoc,
    configuration: &MechanicalConfiguration,
    contours: &[Contour],
    flipped: bool,
    instance_id: Option<&str>,
    fit: Option<&super::placement::BatteryFit>,
) -> Option<MechanicalBattery> {
    let mut projected = document.clone();
    projected.physical_instance_id = instance_id.map(str::to_owned);
    projected.mechanical = Some(configuration.clone());
    if flipped {
        mirror_document_parts(&mut projected, document, &configuration.board_id);
        for reference in &mut projected.board_references {
            if reference.board_id == configuration.board_id {
                reference.enabled = false;
            }
        }
        projected.mirrored_pairs.clear();
    } else {
        // Match `effective_document_with_contours`: preserve `SameBoardLayout`
        // mirror pairs so `gasket_board_outline` keeps the split axis instead of
        // bridging split halves into one contour during battery search.
        projected.mirrored_pairs.retain(|pair| {
            matches!(
                pair.destination,
                boardstudio_model::mirrored_half::MirrorDestination::SameBoardLayout(_)
            )
        });
    }
    super::outline_prep::preview_automatic_battery(&projected, configuration, contours, fit)
}

fn defaults_for_board(
    document: &ProjectDoc,
    mut configuration: MechanicalConfiguration,
    board_id: &str,
) -> MechanicalConfiguration {
    let board = document.boards.iter().find(|board| board.id == board_id);
    let parts = document
        .parts
        .iter()
        .filter(|part| board.is_some_and(|board| board.part_ids.contains(&part.id)))
        .collect::<Vec<_>>();
    if let Some(battery) = &configuration.battery {
        configuration.battery_height = battery.size.z;
    }

    let mut stabilizers = configuration.stabilizers.take().unwrap_or_default();
    stabilizers.retain(|entry| parts.iter().any(|part| part.id == entry.part_id));
    for candidate in
        super::rules::mx_stabilizer_candidates(document, board_id, Some(&configuration))
    {
        if stabilizers
            .iter()
            .any(|entry| entry.part_id == candidate.part_id)
        {
            continue;
        }
        stabilizers.push(candidate.default);
    }
    configuration.stabilizers = Some(stabilizers);
    configuration
}

/// Projects the effective document a target's mechanical resolution sees.
///
/// Installs the resolved effective configuration as `document.mechanical` and, for a
/// physical instance, records `document.physical_instance_id`. The remaining
/// The projected configuration includes authored battery height and stabilizer
/// defaults. Assembly resolution places an automatic battery after resolving ports.
///
/// A flipped instance is mirrored exactly as the host `effective_case_inputs` does:
/// the target board's parts get `pose.at.x = -x`, `pose.rotation = -rotation`, a
/// swapped `side` and a rewritten `side` generator parameter; that board's
/// `board_references` are disabled; and the board's contours are mirrored by negating
/// each point's X and reversing the point order. The mirrored contours are returned
/// so callers can resolve the assembly and replace the scene's target-board contours
/// without recomputing them.
///
/// A missing canonical or instance configuration is not an error here: the structural
/// projection (instance identity, part mirroring, contours) is still meaningful, and
/// callers that require a configuration use [`effective_inputs`] directly. This matches
/// the host projection's previous leniency.
pub fn effective_document(
    document: &ProjectDoc,
    target: &MechanicalTarget,
) -> Result<(ProjectDoc, Vec<Contour>), String> {
    effective_document_with_contours(document, target, &[])
}

pub fn effective_document_with_contours(
    document: &ProjectDoc,
    target: &MechanicalTarget,
    accepted: &[BoardContours],
) -> Result<(ProjectDoc, Vec<Contour>), String> {
    let projected = boardstudio_core_kernel::outline_edit::resolved_doc(document);
    let document = projected.as_ref();
    let (board_id, instance) = super::types::resolve_target(document, target)?;
    let recomputed;
    let per_board = if accepted.iter().any(|entry| entry.board_id == board_id) {
        accepted
    } else {
        let (cache, _, _) = crate::geometry::outlines(document, None, &[]);
        recomputed = board_contours(document, &cache).0;
        &recomputed
    };
    let mut effective = document.clone();
    let flipped = instance.is_some_and(|instance| instance.flipped);
    effective.physical_instance_id = instance.map(|instance| instance.id.clone());
    let contours = match effective_inputs_inner(document, per_board, target, None) {
        Ok(inputs) => {
            effective.mechanical_auto = inputs.automatic;
            effective.mechanical = Some(inputs.configuration);
            inputs.board_contours
        }
        Err(_) => {
            effective.mechanical_auto = false;
            effective.mechanical = None;
            let contours = declared_contours(per_board, &board_id);
            if flipped {
                mirror_contours(contours)
            } else {
                contours
            }
        }
    };

    if flipped {
        mirror_document_parts(&mut effective, document, &board_id);
        for reference in &mut effective.board_references {
            if reference.board_id == board_id {
                reference.enabled = false;
            }
        }
    }

    // Preserve `SameBoardLayout` mirror pairs on non-flipped effective documents
    // so downstream `PartEnvelope` outline recomputation (such as separating
    // pre-tab base contours from PCB gasket tabs) retains the split axis and does
    // not bridge the two halves into one contour.
    if flipped {
        effective.mirrored_pairs.clear();
    } else {
        effective.mirrored_pairs.retain(|pair| {
            matches!(
                pair.destination,
                boardstudio_model::mirrored_half::MirrorDestination::SameBoardLayout(_)
            )
        });
    }
    Ok((effective, contours))
}
