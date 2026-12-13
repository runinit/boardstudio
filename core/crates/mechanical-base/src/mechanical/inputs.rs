//! Core effective mechanical inputs.
//!
//! The single read path that resolves the configuration a board or physical half
//! actually uses: the board's canonical settings, or a physical half's own stored
//! settings with its owning mirror pair's shared construction applied over them
//! (pair ownership) and the pair's linked features projected in, then board
//! thickness, wireless battery defaults and flipped-instance handling. Apply, evaluation, findings and
//! presentation all reuse it. Filled in by the effective-inputs slice.
use crate::geometry::board_contours;
use crate::model::*;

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

/// Resolves the base effective mechanical configuration for a board or physical half,
/// without pair-linked gasket resolution.
///
/// Boards and physical instances with usable geometry can resolve in Auto mode.
/// Disabled or empty targets without a stored construction have no effective inputs.
pub fn effective_inputs_base(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
    include_preview_battery: bool,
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
            if instance.mechanical.is_some() {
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
    if include_preview_battery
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
    Ok(MechanicalInputs {
        gasket_supports: Vec::new(),
        magnetic_rails: Vec::new(),
        configuration,
        automatic,
        parts: effective_parts(document, &board_id, flipped),
        board_contours: contours,
        findings,
        board_id,
    })
}

/// Returns accepted contours for `board_id` when present, otherwise recomputes them.
pub fn resolved_board_contours(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    board_id: &str,
) -> Vec<Contour> {
    let declared = declared_contours(board_contours, board_id);
    if !declared.is_empty() {
        return declared;
    }
    let (cache, _, _) = crate::geometry::outlines(document, None, &[]);
    board_contours_for(document, &cache, board_id)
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

fn resolve_instance_configuration(
    hardware: &HardwareConfiguration,
    instance: &PhysicalBoardInstance,
    board_thickness: f64,
) -> Result<MechanicalConfiguration, String> {
    match instance.construction_ownership {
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

pub fn owning_pair<'a>(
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

pub fn preview_battery(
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
        angle_deg: 0.0,
        recess_in_wedge: true,
        follow_underside: false,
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

pub fn defaults_for_board(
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
/// callers that require a configuration use [`effective_inputs_base`] directly. This matches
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
    let contours = match effective_inputs_base(document, per_board, target, false) {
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
