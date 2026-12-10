//! Pure placement planning: part construction, snap policy and atomic document
//! proposals. Compiles natively so its unit tests run under `cargo test`; the browser
//! hook in `super::hook` is the only part that touches the canvas DOM.
use boardstudio_application::interactions::SnapGuide;
use boardstudio_model::mechanical::pair as mirror_pair_math;
use boardstudio_model::mirrored_half::{MirrorDestination, MirroredPair};
use boardstudio_model::model::{
    Contour, EditOperation, OutlineFeature, Part, PartDefinition, PartKind, Pose2, ProjectDoc,
    SceneDelta, Side, Vec2,
};
use boardstudio_web_ui_model::state::LayoutSnapSettings;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PlacementIntent {
    #[default]
    Existing,
    LinkedCatalogueDefault,
    MirrorOnly,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PendingPart {
    pub definition: PartDefinition,
    pub part: Part,
    pub at: Vec2,
}

pub fn controller_part(
    definition: PartDefinition,
    part_id: String,
    reference: String,
    at: Vec2,
) -> Option<PendingPart> {
    matches!(definition.kind, PartKind::Controller)
        .then(|| component_part(definition, part_id, reference, at))
}

pub fn component_part(
    definition: PartDefinition,
    part_id: String,
    reference: String,
    at: Vec2,
) -> PendingPart {
    PendingPart {
        part: Part {
            keycap: None,
            outline: None,
            id: part_id,
            definition_id: definition.id.clone(),
            reference,
            pose: Pose2 { at, rotation: 0.0 },
            side: Side::Front,
            // Ticket 13: drops start detached; Core anchors them to the
            // nearest key of the drop half on AddPart.
            anchor: None,
            locked: None,
            properties: None,
            generator_parameters: definition
                .generator
                .as_ref()
                .map(|generator| generator.parameters.clone()),
        },
        definition,
        at,
    }
}

pub(crate) fn placement_source_definition(
    accepted: &ProjectDoc,
    module_definition_id: &str,
    source: PartDefinition,
) -> PartDefinition {
    if !accepted
        .definitions
        .iter()
        .any(|definition| definition.id == source.id && definition != &source)
    {
        return source;
    }

    let base_id = format!(
        "module-source/{}/{}:{}/{}",
        module_definition_id.len(),
        module_definition_id,
        source.id.len(),
        source.id
    );
    for suffix in 0u32.. {
        let id = if suffix == 0 {
            base_id.clone()
        } else {
            format!("{base_id}/{suffix}")
        };
        let mut candidate = source.clone();
        candidate.id = id;
        if let Some(profile) = &mut candidate.mechanical_profile {
            profile.definition_id = candidate.id.clone();
        }
        match accepted
            .definitions
            .iter()
            .find(|definition| definition.id == candidate.id)
        {
            Some(existing) if existing == &candidate => return candidate,
            Some(_) => continue,
            None => return candidate,
        }
    }
    unreachable!("A finite project cannot exhaust component definition identities")
}

pub fn update_pending_part(pending: &mut PendingPart, at: Vec2) {
    pending.at = at;
    pending.part.pose.at = at;
}

pub fn canvas_world_center(
    min_x: f64,
    max_x: f64,
    min_y: f64,
    max_y: f64,
    camera_pan: Vec2,
) -> Vec2 {
    Vec2 {
        x: (min_x + max_x) * 0.5 + camera_pan.x,
        y: (min_y + max_y) * 0.5 + camera_pan.y,
    }
}

pub fn pointer_release_commits(button: i16) -> bool {
    button == 0
}

pub(crate) fn document_with_pending_definition(
    document: &ProjectDoc,
    definition: &PartDefinition,
) -> ProjectDoc {
    let mut snap_document = document.clone();
    if !snap_document
        .definitions
        .iter()
        .any(|existing| existing.id == definition.id)
    {
        snap_document.definitions.push(definition.clone());
    }
    snap_document
}

/// Snap-unit pitch: the selected matrix pitch, or 19.05 mm when none is selected
/// (ticket 08 decision 1).
pub(crate) fn snap_pitch(pitch: Option<Vec2>) -> Vec2 {
    pitch.unwrap_or(Vec2 { x: 19.05, y: 19.05 })
}

pub(crate) fn grid_snap_point(at: Vec2, snap_fraction: f64, pitch: Option<Vec2>) -> Vec2 {
    if snap_fraction == 0.0 {
        return at;
    }
    let pitch = snap_pitch(pitch);
    let step = if snap_fraction.is_finite() {
        if snap_fraction < 0.0 {
            -snap_fraction
        } else {
            pitch.x.max(0.001) * snap_fraction
        }
    } else {
        pitch.x.max(0.001) * 0.25
    }
    .max(0.001);
    let step_y = if snap_fraction.is_finite() {
        if snap_fraction < 0.0 {
            -snap_fraction
        } else {
            pitch.y.max(0.001) * snap_fraction
        }
    } else {
        pitch.y.max(0.001) * 0.25
    }
    .max(0.001);
    Vec2 {
        x: (at.x / step).round() * step,
        y: (at.y / step_y).round() * step_y,
    }
}

pub struct PlacementSnapOptions {
    pub snap_fraction: f64,
    pub geometry_snap: bool,
    pub gap: Option<f64>,
    pub free: bool,
    /// Selected matrix pitch; `None` keeps the 19.05 mm default when nothing is
    /// selected (ticket 08 decision 1: snap units are pitch x snap fraction).
    pub pitch: Option<Vec2>,
}

pub fn placement_gap(settings: &LayoutSnapSettings) -> Option<f64> {
    crate::objects::gesture_snap_inputs(settings, None, None).gap
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlacementSnapResult {
    pub at: Vec2,
    pub guide: Option<SnapGuide>,
}

/// Active board's outline contours from `SceneDelta` (falling back to legacy
/// single-board `scene.contours` when `board_contours` has no entry).
pub fn board_contours_for_board<'a>(
    document: &ProjectDoc,
    scene: &'a SceneDelta,
    board_id: &str,
) -> Option<&'a [Contour]> {
    scene
        .board_contours
        .iter()
        .find(|entry| entry.board_id == board_id)
        .map(|entry| entry.contours.as_slice())
        .or_else(|| {
            (document.boards.len() <= 1 && !scene.contours.is_empty())
                .then_some(scene.contours.as_slice())
        })
}

pub fn snap_placement_at(
    document: &ProjectDoc,
    board_id: &str,
    pending: &PendingPart,
    at: Vec2,
    options: PlacementSnapOptions,
) -> Vec2 {
    snap_placement_with_contours(document, board_id, pending, at, options, None).at
}

pub fn snap_placement_with_contours(
    document: &ProjectDoc,
    board_id: &str,
    pending: &PendingPart,
    at: Vec2,
    options: PlacementSnapOptions,
    board_contours: Option<&[Contour]>,
) -> PlacementSnapResult {
    if options.free {
        return PlacementSnapResult { at, guide: None };
    }
    // Ticket 08 decision 1: snap units are the selected pitch x the snap fraction;
    // 19.05 mm applies only when no matrix is selected.
    let grid = grid_snap_point(at, options.snap_fraction, options.pitch);
    if !options.geometry_snap {
        return PlacementSnapResult {
            at: grid,
            guide: None,
        };
    }
    let mut moving = pending.part.clone();
    moving.pose.at = at;
    match boardstudio_application::interactions::snap_part_in_board_with_contours(
        document,
        board_id,
        &moving,
        2.0,
        options.gap,
        board_contours,
    ) {
        Some(guide) => PlacementSnapResult {
            at: guide.at,
            guide: Some(guide),
        },
        None => PlacementSnapResult {
            at: grid,
            guide: None,
        },
    }
}

pub fn placement_operation(
    accepted: &ProjectDoc,
    board_id: &str,
    definition: &PartDefinition,
    part: &Part,
    layout_id: Option<&str>,
) -> Result<EditOperation, String> {
    if part.definition_id != definition.id || part.id.is_empty() || part.reference.is_empty() {
        return Err("The prepared component placement is incomplete.".into());
    }
    if accepted.parts.iter().any(|existing| existing.id == part.id) {
        return Err("The component placement identity already exists.".into());
    }
    let board_index = accepted
        .boards
        .iter()
        .position(|board| board.id == board_id)
        .ok_or_else(|| "The selected board is no longer available.".to_string())?;
    if accepted
        .parts
        .iter()
        .any(|existing| existing.reference == part.reference)
    {
        return Err("The component reference is already in use.".into());
    }

    let mut proposed = accepted.clone();
    match proposed
        .definitions
        .iter()
        .find(|existing| existing.id == definition.id)
    {
        Some(existing) if existing != definition => {
            return Err("The selected component definition changed before placement.".into());
        }
        Some(_) => {}
        None => proposed.definitions.push(definition.clone()),
    }
    proposed.parts.push(part.clone());
    let board = &mut proposed.boards[board_index];
    if !board.part_ids.contains(&part.id) {
        board.part_ids.push(part.id.clone());
    }
    let board_outlines = board
        .outline_ids
        .iter()
        .cloned()
        .collect::<std::collections::BTreeSet<_>>();
    for outline in &mut proposed.outline {
        if let OutlineFeature::PartEnvelope { id, part_ids, .. } = outline
            && board_outlines.contains(id)
            && !part_ids.contains(&part.id)
        {
            part_ids.push(part.id.clone());
        }
    }
    if let Some(layout_id) = layout_id {
        let layout = proposed
            .layouts
            .iter_mut()
            .find(|layout| layout.id == layout_id && layout.board_id == board_id)
            .ok_or_else(|| {
                "The selected layout is no longer available on this board.".to_string()
            })?;
        if !layout.part_ids.contains(&part.id) {
            layout.part_ids.push(part.id.clone());
        }
    }
    Ok(EditOperation::ReplaceDocument {
        document: Box::new(proposed),
    })
}

fn unique_native_pair_for_board<'a>(
    document: &'a ProjectDoc,
    board_id: &str,
    mirror_only: bool,
) -> Result<Option<&'a boardstudio_model::model::MechanicalMirrorPair>, String> {
    let Some(hardware) = document.hardware.as_ref() else {
        return Ok(None);
    };
    let mut matching_pairs = hardware.pairs.iter().filter(|pair| {
        pair.halves.as_ref().is_some_and(|halves| {
            if mirror_only {
                halves.mirror_board_id == board_id
            } else {
                halves.source_board_id == board_id || halves.mirror_board_id == board_id
            }
        })
    });
    let Some(pair) = matching_pairs.next() else {
        return Ok(None);
    };
    if matching_pairs.next().is_some() {
        return Err("The selected board has ambiguous mirrored-half ownership.".into());
    }
    let Some(halves) = pair.halves.as_ref() else {
        return Ok(None);
    };
    if halves.source_board_id == halves.mirror_board_id {
        return Err("The mirrored halves do not identify distinct boards.".into());
    }
    if [
        halves.source_board_id.as_str(),
        halves.mirror_board_id.as_str(),
    ]
    .into_iter()
    .any(|id| {
        document
            .boards
            .iter()
            .filter(|board| board.id == id)
            .count()
            != 1
    }) {
        return Err("The selected pair no longer owns unique board records.".into());
    }
    Ok(Some(pair))
}

pub(crate) fn same_board_mirror_pair_for_board<'a>(
    document: &'a ProjectDoc,
    board_id: &str,
) -> Option<(&'a MirroredPair, &'a str, &'a str)> {
    let mut matches = document.mirrored_pairs.iter().filter_map(|pair| {
        let (
            MirrorDestination::SameBoardLayout(source_id),
            MirrorDestination::SameBoardLayout(dest_id),
        ) = (&pair.source, &pair.destination)
        else {
            return None;
        };
        let source_ok = document
            .layouts
            .iter()
            .any(|layout| layout.id == *source_id && layout.board_id == board_id);
        let dest_ok = document
            .layouts
            .iter()
            .any(|layout| layout.id == *dest_id && layout.board_id == board_id);
        (source_ok && dest_ok).then_some((pair, source_id.as_str(), dest_id.as_str()))
    });
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

pub(crate) fn default_mirrored_source_layout_id<'a>(
    document: &'a ProjectDoc,
    board_id: &str,
) -> Option<&'a str> {
    same_board_mirror_pair_for_board(document, board_id).map(|(_, source_id, _)| source_id)
}

fn source_layout_centroid(document: &ProjectDoc, source_layout_id: &str) -> Option<Vec2> {
    let layout = document
        .layouts
        .iter()
        .find(|layout| layout.id == source_layout_id)?;
    let mut sum_x = 0.0;
    let mut sum_y = 0.0;
    let mut count = 0usize;
    let mut include_part = |part_id: &str| {
        if let Some(part) = document.parts.iter().find(|part| part.id == part_id) {
            sum_x += part.pose.at.x;
            sum_y += part.pose.at.y;
            count += 1;
        }
    };
    for part_id in &layout.part_ids {
        include_part(part_id);
    }
    for matrix_id in &layout.matrix_ids {
        if let Some(matrix) = document
            .matrices
            .iter()
            .find(|matrix| matrix.id == *matrix_id)
        {
            for part_id in &matrix.part_ids {
                include_part(part_id);
            }
        }
    }
    (count > 0).then(|| Vec2 {
        x: sum_x / count as f64,
        y: sum_y / count as f64,
    })
}

fn is_on_mirror_side(
    document: &ProjectDoc,
    source_layout_id: &str,
    mapping: Pose2,
    at: Vec2,
) -> bool {
    let Some(source_center) = source_layout_centroid(document, source_layout_id) else {
        return false;
    };
    let dest_center = mirror_pair_math::forward(mapping, source_center);
    let dist_sq = |a: Vec2, b: Vec2| {
        let dx = a.x - b.x;
        let dy = a.y - b.y;
        dx * dx + dy * dy
    };
    dist_sq(at, dest_center) + 1e-6 < dist_sq(at, source_center)
}

pub(crate) fn mirrored_preview_pose(
    document: &ProjectDoc,
    board_id: &str,
    layout_id: Option<&str>,
    at: Vec2,
) -> Option<Vec2> {
    let (pair, source_id, dest_id) = same_board_mirror_pair_for_board(document, board_id)?;
    let layout_id = layout_id.unwrap_or(source_id);
    if layout_id != source_id && layout_id != dest_id {
        return None;
    }
    if layout_id == dest_id || is_on_mirror_side(document, source_id, pair.mapping, at) {
        Some(mirror_pair_math::inverse(pair.mapping, at))
    } else {
        Some(mirror_pair_math::forward(pair.mapping, at))
    }
}

fn normalize_same_board_mirror_drop(
    document: &ProjectDoc,
    board_id: &str,
    layout_id: Option<&str>,
    part: &Part,
) -> (Option<String>, Part) {
    let Some((pair, source_id, dest_id)) = same_board_mirror_pair_for_board(document, board_id)
    else {
        return (layout_id.map(str::to_owned), part.clone());
    };
    let effective = layout_id.unwrap_or(source_id);
    if effective != source_id && effective != dest_id {
        return (Some(effective.to_owned()), part.clone());
    }
    let mut normalized = part.clone();
    let dropped_on_mirror_side =
        effective == dest_id || is_on_mirror_side(document, source_id, pair.mapping, part.pose.at);
    if dropped_on_mirror_side {
        normalized.pose.at = mirror_pair_math::inverse(pair.mapping, normalized.pose.at);
        normalized.pose.rotation =
            mirror_pair_math::forward_angle(pair.mapping, normalized.pose.rotation);
    }
    (Some(source_id.to_owned()), normalized)
}

pub(crate) fn placement_operation_for_intent(
    accepted: &ProjectDoc,
    board_id: &str,
    definition: &PartDefinition,
    part: &Part,
    layout_id: Option<&str>,
    intent: PlacementIntent,
) -> Result<EditOperation, String> {
    match intent {
        PlacementIntent::Existing => {
            placement_operation(accepted, board_id, definition, part, layout_id)
        }
        PlacementIntent::LinkedCatalogueDefault => {
            if same_board_mirror_pair_for_board(accepted, board_id).is_some() {
                let (resolved_layout_id, resolved_part) =
                    normalize_same_board_mirror_drop(accepted, board_id, layout_id, part);
                return Ok(EditOperation::AddPart {
                    part: resolved_part,
                    board_id: Some(board_id.to_owned()),
                    definition: Some(definition.clone()),
                    layout_id: resolved_layout_id,
                });
            }
            if unique_native_pair_for_board(accepted, board_id, false)?.is_some() {
                return Ok(EditOperation::AddPart {
                    part: part.clone(),
                    board_id: Some(board_id.to_owned()),
                    definition: Some(definition.clone()),
                    layout_id: layout_id.map(str::to_owned),
                });
            }
            placement_operation(accepted, board_id, definition, part, layout_id)
        }
        PlacementIntent::MirrorOnly => {
            if unique_native_pair_for_board(accepted, board_id, true)?.is_none() {
                return Err("The selected board is no longer the unique mirror half.".into());
            }
            Ok(EditOperation::AddMirrorOnlyPart {
                part: part.clone(),
                board_id: board_id.to_owned(),
                definition: Some(definition.clone()),
                layout_id: layout_id.map(str::to_owned),
            })
        }
    }
}

pub fn next_component_reference(document: &ProjectDoc, kind: &PartKind) -> String {
    let prefix = match kind {
        PartKind::Switch => 'S',
        PartKind::Controller => 'U',
        PartKind::Encoder => 'E',
        PartKind::Connector | PartKind::Passive | PartKind::Custom | PartKind::Utility => 'J',
    };
    let occupied = document
        .parts
        .iter()
        .filter_map(|part| part.reference.strip_prefix(prefix))
        .filter_map(|number| number.parse::<u32>().ok())
        .collect::<std::collections::BTreeSet<_>>();
    let next = (1..=u32::MAX)
        .find(|candidate| !occupied.contains(candidate))
        .unwrap_or(1);
    format!("{prefix}{next}")
}

#[cfg(test)]
mod behavior_tests;
