use std::collections::{BTreeMap, BTreeSet};

use crate::model::{Board, EdgeAnchor, Matrix, Part, ProjectDoc};
use crate::{MirrorDestination, MirrorOverride, MirroredPair};
use boardstudio_model::mirrored_half::{
    members, mirrored_entity_id, mirrored_part_id, owns_matrix,
};

/// Geometry for consumers. This type has no archive encoder.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedDoc {
    geometry: ProjectDoc,
    targets_by_source: BTreeMap<String, Vec<String>>,
}

impl ResolvedDoc {
    pub fn geometry(&self) -> &ProjectDoc {
        &self.geometry
    }

    pub fn affected_targets<'a>(
        &'a self,
        sources: &'a [String],
    ) -> impl Iterator<Item = &'a String> {
        sources
            .iter()
            .filter_map(|source| self.targets_by_source.get(source))
            .flatten()
    }
}

/// Borrow unpaired documents and move the projected geometry out for read-only callers.
pub fn resolved_document(document: &ProjectDoc) -> std::borrow::Cow<'_, ProjectDoc> {
    project_if_paired(document).map_or(std::borrow::Cow::Borrowed(document), |projected| {
        std::borrow::Cow::Owned(projected.geometry)
    })
}

/// Only paired documents need separate geometry and a source-to-target index.
pub fn project_if_paired(document: &ProjectDoc) -> Option<ResolvedDoc> {
    (!document.mirrored_pairs.is_empty()).then(|| project_document(document))
}

pub fn project_document(canonical: &ProjectDoc) -> ResolvedDoc {
    let mut geometry = canonical.clone();
    let mut targets_by_source = BTreeMap::<String, Vec<String>>::new();
    let parts: BTreeMap<_, _> = canonical
        .parts
        .iter()
        .map(|part| (part.id.as_str(), part))
        .collect();

    for mirror in &canonical.mirrored_pairs {
        project_pair(
            canonical,
            mirror,
            &parts,
            &mut geometry,
            &mut targets_by_source,
        );
    }
    ResolvedDoc {
        geometry,
        targets_by_source,
    }
}

fn project_pair(
    canonical: &ProjectDoc,
    mirror: &MirroredPair,
    parts: &BTreeMap<&str, &Part>,
    geometry: &mut ProjectDoc,
    targets_by_source: &mut BTreeMap<String, Vec<String>>,
) {
    let Some(sources) = members(canonical, &mirror.source) else {
        return;
    };
    let matrices: Vec<_> = canonical
        .matrices
        .iter()
        .filter(|matrix| owns_matrix(canonical, &mirror.source, matrix))
        .collect();
    let (projected, ids) = project_parts(
        canonical,
        mirror,
        parts,
        sources,
        &matrices,
        targets_by_source,
    );

    let Some(board_id) =
        resolve_destination_board_id(mirror, &projected, &matrices, &ids, geometry)
    else {
        return;
    };
    let Some(board_index) = geometry
        .boards
        .iter()
        .position(|board| board.id == board_id)
    else {
        return;
    };

    for part in &projected {
        if !geometry.boards[board_index].part_ids.contains(&part.id) {
            geometry.boards[board_index].part_ids.push(part.id.clone());
        }
    }
    if matches!(mirror.destination, MirrorDestination::SameBoardLayout(_)) {
        project_same_board_outlines(mirror, board_index, &ids, geometry);
    }
    project_keycap_settings(mirror, &matrices, &ids, geometry);
    project_matrices(
        mirror,
        &board_id,
        &matrices,
        &ids,
        geometry,
        targets_by_source,
    );
    project_nets(canonical, mirror, board_index, &ids, geometry);

    if let MirrorDestination::SecondBoard(source_board_id) = &mirror.source
        && let Some(source_board) = canonical
            .boards
            .iter()
            .find(|board| &board.id == source_board_id)
    {
        project_second_board_extras(
            canonical,
            mirror,
            source_board,
            &board_id,
            board_index,
            &ids,
            geometry,
        );
    }

    for part in projected {
        if !geometry.parts.iter().any(|item| item.id == part.id) {
            geometry.parts.push(part);
        }
    }
}

fn project_parts<'a>(
    canonical: &'a ProjectDoc,
    mirror: &'a MirroredPair,
    parts: &BTreeMap<&str, &Part>,
    member_ids: &'a [String],
    matrices: &[&'a Matrix],
    targets_by_source: &mut BTreeMap<String, Vec<String>>,
) -> (Vec<Part>, BTreeMap<&'a str, String>) {
    let sources: BTreeSet<_> = member_ids
        .iter()
        .chain(matrices.iter().flat_map(|matrix| &matrix.part_ids))
        .collect();
    let overrides: BTreeMap<_, _> = mirror
        .overrides
        .iter()
        .map(|item| (item.source_id.as_str(), &item.state))
        .collect();
    let mut projected = Vec::new();
    let mut ids = BTreeMap::new();
    for source_id in &sources {
        let source = parts.get(source_id.as_str()).copied();
        if let Some(part) = project_part(
            canonical,
            mirror,
            source,
            overrides.get(source_id.as_str()).copied(),
        ) {
            ids.insert(source_id.as_str(), part.id.clone());
            targets_by_source
                .entry((*source_id).clone())
                .or_default()
                .push(part.id.clone());
            projected.push(part);
        }
    }
    for (source_id, state) in overrides {
        if !ids.contains_key(source_id)
            && !sources.iter().any(|id| id.as_str() == source_id)
            && let MirrorOverride::Local(part) = state
        {
            projected.push((**part).clone());
        }
    }
    (projected, ids)
}

fn resolve_destination_board_id(
    mirror: &MirroredPair,
    projected: &[Part],
    matrices: &[&Matrix],
    ids: &BTreeMap<&str, String>,
    geometry: &mut ProjectDoc,
) -> Option<String> {
    match &mirror.destination {
        MirrorDestination::SecondBoard(board_id) => Some(board_id.clone()),
        MirrorDestination::SameBoardLayout(layout_id) => {
            let layout = geometry
                .layouts
                .iter_mut()
                .find(|layout| &layout.id == layout_id)?;
            for part_id in projected
                .iter()
                .filter(|part| {
                    !matrices.iter().any(|matrix| {
                        matrix
                            .part_ids
                            .iter()
                            .any(|id| ids.get(id.as_str()) == Some(&part.id))
                    })
                })
                .map(|part| &part.id)
            {
                if !layout.part_ids.contains(part_id) {
                    layout.part_ids.push(part_id.clone());
                }
            }
            for matrix in matrices {
                let id = mirrored_entity_id(mirror, "matrix", &matrix.id);
                if !layout.matrix_ids.contains(&id) {
                    layout.matrix_ids.push(id);
                }
            }
            Some(layout.board_id.clone())
        }
    }
}

fn extend_envelopes(
    part_ids_map: &BTreeMap<&str, String>,
    features: &mut [crate::model::OutlineFeature],
    filter_ids: Option<&[String]>,
) {
    for feature in features {
        if filter_ids.is_none_or(|ids| ids.iter().any(|id| id == feature.id()))
            && let crate::model::OutlineFeature::PartEnvelope { part_ids, .. } = feature
        {
            let additions: Vec<_> = part_ids
                .iter()
                .filter_map(|source_id| part_ids_map.get(source_id.as_str()))
                .filter(|target_id| !part_ids.contains(target_id))
                .cloned()
                .collect();
            part_ids.extend(additions);
        }
    }
}

fn feature_axis_bounds(
    mapping: crate::model::Pose2,
    feature: &crate::model::OutlineFeature,
) -> Option<(f64, f64)> {
    use crate::model::OutlineFeature;
    let half_rad = (mapping.rotation * 0.5).to_radians();
    let (nx, ny) = (half_rad.cos(), half_rad.sin());
    let (mx, my) = (mapping.at.x * 0.5, mapping.at.y * 0.5);
    let signed_dist = |x: f64, y: f64| (x - mx) * nx + (y - my) * ny;
    match feature {
        OutlineFeature::Polygon {
            anchor_part_id: None,
            points,
            ..
        } if !points.is_empty() => {
            let mut min_d = f64::INFINITY;
            let mut max_d = f64::NEG_INFINITY;
            for pt in points {
                let d = signed_dist(pt.x, pt.y);
                min_d = min_d.min(d);
                max_d = max_d.max(d);
            }
            Some((min_d, max_d))
        }
        OutlineFeature::Rect {
            anchor_part_id: None,
            center,
            size,
            ..
        } => {
            let d = signed_dist(center.x, center.y);
            let r = size.x.hypot(size.y) * 0.5;
            Some((d - r, d + r))
        }
        _ => None,
    }
}

fn mirror_feature_list(
    mirror: &MirroredPair,
    ids: &BTreeMap<&str, String>,
    features: &mut Vec<crate::model::OutlineFeature>,
    filter_ids: Option<&[String]>,
) -> Vec<String> {
    let mirror_prefix = format!("{}/{}/outline/", mirror.id.len(), mirror.id);
    let existing_ids: BTreeSet<String> = features.iter().map(|f| f.id().to_owned()).collect();
    let unmirrored_bounds: Vec<(String, Option<(f64, f64)>)> = features
        .iter()
        .filter(|f| filter_ids.is_none_or(|allowed| allowed.iter().any(|id| id == f.id())))
        .filter(|f| !f.id().starts_with(&mirror_prefix))
        .map(|f| (f.id().to_owned(), feature_axis_bounds(mirror.mapping, f)))
        .collect();
    let mut added_ids = Vec::new();
    let mut additions = Vec::new();
    for feature in features.iter() {
        if filter_ids.is_some_and(|allowed| !allowed.iter().any(|id| id == feature.id())) {
            continue;
        }
        if matches!(feature, crate::model::OutlineFeature::PartEnvelope { .. })
            || feature.id().starts_with(&mirror_prefix)
        {
            continue;
        }
        let target_id = mirrored_entity_id(mirror, "outline", feature.id());
        if existing_ids.contains(&target_id) {
            continue;
        }
        if let Some((min_d, max_d)) = feature_axis_bounds(mirror.mapping, feature) {
            if min_d < -1.0 && max_d > 1.0 {
                continue;
            }
            let center = (min_d + max_d) * 0.5;
            // Avoid duplicating features when an unmirrored opposite-side contour already exists.
            let has_opposite_unmirrored = unmirrored_bounds.iter().any(|(other_id, bounds)| {
                other_id != feature.id()
                    && bounds.is_some_and(|(omin, omax)| {
                        let ocenter = (omin + omax) * 0.5;
                        center.abs() > 0.5 && ocenter * center < 0.0
                    })
            });
            if has_opposite_unmirrored {
                continue;
            }
        }
        if let Some(projected) = crate::reflect::outline(mirror, feature, ids) {
            added_ids.push(projected.id().to_owned());
            additions.push(projected);
        }
    }
    features.extend(additions);
    added_ids
}

fn project_same_board_outlines(
    mirror: &MirroredPair,
    board_index: usize,
    ids: &BTreeMap<&str, String>,
    geometry: &mut ProjectDoc,
) {
    let board_id = geometry.boards[board_index].id.clone();
    let board_outline_ids = geometry.boards[board_index].outline_ids.clone();
    extend_envelopes(ids, &mut geometry.outline, Some(&board_outline_ids));
    let added_top =
        mirror_feature_list(mirror, ids, &mut geometry.outline, Some(&board_outline_ids));
    for id in added_top {
        if !geometry.boards[board_index].outline_ids.contains(&id) {
            geometry.boards[board_index].outline_ids.push(id);
        }
    }
    if let Some(board_outline) = geometry
        .board_outlines
        .iter_mut()
        .find(|state| state.board_id == board_id)
    {
        for version in &mut board_outline.versions {
            extend_envelopes(ids, &mut version.geometry.features, None);
            mirror_feature_list(mirror, ids, &mut version.geometry.features, None);
        }
        if let Some(snapshot) = &mut board_outline.generated_last_valid {
            extend_envelopes(ids, &mut snapshot.features, None);
            mirror_feature_list(mirror, ids, &mut snapshot.features, None);
        }
    }
}

fn project_keycap_settings(
    mirror: &MirroredPair,
    matrices: &[&Matrix],
    ids: &BTreeMap<&str, String>,
    geometry: &mut ProjectDoc,
) {
    let Some(keycaps) = &mut geometry.keycaps else {
        return;
    };
    for (source_id, target_id) in ids {
        if let Some(settings) = keycaps.keys.get(*source_id).cloned() {
            keycaps.keys.entry(target_id.clone()).or_insert(settings);
        }
    }
    for matrix in matrices {
        if let Some(settings) = keycaps.matrices.get(&matrix.id).cloned() {
            keycaps
                .matrices
                .entry(mirrored_entity_id(mirror, "matrix", &matrix.id))
                .or_insert(settings);
        }
    }
}

fn project_matrices(
    mirror: &MirroredPair,
    board_id: &str,
    matrices: &[&Matrix],
    ids: &BTreeMap<&str, String>,
    geometry: &mut ProjectDoc,
    targets_by_source: &mut BTreeMap<String, Vec<String>>,
) {
    for source_matrix in matrices {
        let mut matrix = crate::reflect::matrix(mirror, source_matrix, board_id);
        matrix.part_ids = source_matrix
            .part_ids
            .iter()
            .filter_map(|id| ids.get(id.as_str()).cloned())
            .collect();
        targets_by_source
            .entry(source_matrix.id.clone())
            .or_default()
            .push(matrix.id.clone());
        if !geometry.matrices.iter().any(|item| item.id == matrix.id) {
            geometry.matrices.push(matrix);
        }
    }
}

fn project_nets(
    canonical: &ProjectDoc,
    mirror: &MirroredPair,
    board_index: usize,
    ids: &BTreeMap<&str, String>,
    geometry: &mut ProjectDoc,
) {
    for source_net in &canonical.nets {
        let pins: Vec<_> = source_net
            .pins
            .iter()
            .filter_map(|pin| {
                let mut target = pin.clone();
                target.part_id.clone_from(ids.get(pin.part_id.as_str())?);
                Some(target)
            })
            .collect();
        if pins.is_empty() {
            continue;
        }
        match &mirror.destination {
            MirrorDestination::SecondBoard(_) => {
                let mut net = source_net.clone();
                net.id = mirrored_entity_id(mirror, "net", &source_net.id);
                net.pins = pins;
                if !geometry.boards[board_index].net_ids.contains(&net.id) {
                    geometry.boards[board_index].net_ids.push(net.id.clone());
                }
                if !geometry.nets.iter().any(|item| item.id == net.id) {
                    geometry.nets.push(net);
                }
            }
            MirrorDestination::SameBoardLayout(_) => {
                if let Some(net) = geometry.nets.iter_mut().find(|net| net.id == source_net.id) {
                    for pin in pins {
                        if !net.pins.contains(&pin) {
                            net.pins.push(pin);
                        }
                    }
                }
            }
        }
    }
}

fn project_second_board_extras(
    canonical: &ProjectDoc,
    mirror: &MirroredPair,
    source_board: &Board,
    board_id: &str,
    board_index: usize,
    ids: &BTreeMap<&str, String>,
    geometry: &mut ProjectDoc,
) {
    project_hardware(canonical, mirror, source_board, board_id, ids, geometry);
    if let Some(keycaps) = &mut geometry.keycaps
        && let Some(settings) = keycaps.boards.get(&source_board.id).cloned()
    {
        keycaps
            .boards
            .entry(board_id.to_owned())
            .or_insert(settings);
    }
    project_modules(canonical, mirror, source_board, board_id, ids, geometry);
    for feature in canonical
        .outline
        .iter()
        .filter(|feature| source_board.outline_ids.iter().any(|id| id == feature.id()))
    {
        if let Some(feature) = crate::reflect::outline(mirror, feature, ids) {
            let id = feature.id().to_owned();
            if !geometry.boards[board_index].outline_ids.contains(&id) {
                geometry.boards[board_index].outline_ids.push(id.clone());
            }
            if !geometry.outline.iter().any(|item| item.id() == id) {
                geometry.outline.push(feature);
            }
        }
    }
    if let Some(source_outline) = canonical
        .board_outlines
        .iter()
        .find(|item| item.board_id == source_board.id)
        && !geometry
            .board_outlines
            .iter()
            .any(|item| item.board_id == board_id)
    {
        geometry.board_outlines.push(crate::reflect::board_outline(
            mirror,
            source_outline,
            board_id,
            ids,
        ));
    }
}

fn project_hardware(
    canonical: &ProjectDoc,
    mirror: &MirroredPair,
    source_board: &Board,
    board_id: &str,
    ids: &BTreeMap<&str, String>,
    geometry: &mut ProjectDoc,
) {
    let (Some(authored), Some(resolved)) = (&canonical.hardware, &mut geometry.hardware) else {
        return;
    };
    let source_instance = authored
        .instances
        .iter()
        .find(|item| item.board_id == source_board.id);
    let authored_config = source_instance
        .and_then(|item| item.mechanical.as_ref())
        .or_else(|| {
            canonical
                .mechanical
                .as_ref()
                .filter(|item| item.board_id == source_board.id)
        });
    for instance in resolved
        .instances
        .iter_mut()
        .filter(|item| item.board_id == board_id)
    {
        if let Some(config) = authored_config {
            instance.mechanical = Some(crate::reflect::mechanical(mirror, config, board_id));
        }
        if let Some(source) = source_instance {
            instance.controller_part_id = source
                .controller_part_id
                .as_ref()
                .and_then(|id| ids.get(id.as_str()).cloned());
        }
    }
    if !authored.boards.iter().any(|item| item.board_id == board_id)
        && let Some(source) = authored
            .boards
            .iter()
            .find(|item| item.board_id == source_board.id)
    {
        let mut target = source.clone();
        target.board_id = board_id.to_owned();
        target.controller_part_id = source
            .controller_part_id
            .as_ref()
            .and_then(|id| ids.get(id.as_str()).cloned());
        target.key_bindings = source
            .key_bindings
            .iter()
            .filter_map(|(id, value)| Some((ids.get(id.as_str())?.clone(), value.clone())))
            .collect();
        target.protected_handoff = None;
        resolved.boards.push(target);
    }
}

fn project_modules(
    canonical: &ProjectDoc,
    mirror: &MirroredPair,
    source_board: &Board,
    board_id: &str,
    ids: &BTreeMap<&str, String>,
    geometry: &mut ProjectDoc,
) {
    for module in canonical
        .modules
        .iter()
        .filter(|module| module.host_board_id == source_board.id)
    {
        let mut projected = module.clone();
        projected.id = mirrored_entity_id(mirror, "module", &module.id);
        projected.host_board_id = board_id.to_owned();
        projected.host_instance_id = None;
        let pose = crate::reflect::pose(
            mirror.mapping,
            crate::model::Pose2 {
                at: module.at,
                rotation: module.rotation,
            },
        );
        projected.at = pose.at;
        projected.rotation = pose.rotation;
        if let Some(connection) = &mut projected.connection {
            if let Some(id) = ids.get(connection.host_connector_part_id.as_str()) {
                connection.host_connector_part_id.clone_from(id);
                if let Some(upstream) = &mut connection.upstream_module_id {
                    *upstream = mirrored_entity_id(mirror, "module", upstream);
                }
            } else {
                projected.connection = None;
            }
        }
        if !geometry.modules.iter().any(|item| item.id == projected.id) {
            geometry.modules.push(projected);
        }
    }
}

/// Reflects an edge-anchor fingerprint through the pair map: the reference
/// point travels with translation, the outward with rotation only, the
/// fraction flips (the pair map is orientation-reversing for every rotation,
/// like `pair::reflect_opening`'s winding reversal, so the mirrored point
/// sits at `1 - fraction` along the mirrored edge), and the region follows
/// the destination when it names the source side. `outline-{i}` regions and
/// second-board layouts keep their names; evaluation matches them
/// geometrically against the reflected fingerprint.
fn reflect_edge_anchor(mirror: &MirroredPair, edge: &mut EdgeAnchor) {
    use boardstudio_model::mechanical::pair;
    edge.reference = pair::forward(mirror.mapping, edge.reference);
    edge.outward = pair::forward_vector(mirror.mapping, edge.outward);
    edge.fraction = 1.0 - edge.fraction;
    match (&mirror.source, &mirror.destination) {
        (
            MirrorDestination::SameBoardLayout(source),
            MirrorDestination::SameBoardLayout(destination),
        ) if edge.region == *source => {
            edge.region = destination.clone();
        }
        (MirrorDestination::SecondBoard(source), MirrorDestination::SecondBoard(destination))
            if edge.board_id == *source =>
        {
            edge.board_id = destination.clone();
        }
        _ => {}
    }
}

fn project_part(
    doc: &ProjectDoc,
    mirror: &MirroredPair,
    source: Option<&Part>,
    state: Option<&MirrorOverride>,
) -> Option<Part> {
    match state {
        Some(MirrorOverride::Local(part)) => return Some((**part).clone()),
        Some(MirrorOverride::Omitted) => return None,
        _ => {}
    }

    let mut part = source?.clone();
    part.id = mirrored_part_id(doc, mirror, &part.id);
    if let Some(anchor) = &mut part.anchor {
        if let Some(edge) = anchor.edge.as_mut() {
            // Slice 2: the edge anchor lives on the source part and the
            // derived copy evaluates on the mirrored ring, so the fingerprint
            // travels through the pair map (slanted edges included) and the
            // region follows the destination layout when it names the source.
            reflect_edge_anchor(mirror, edge);
        } else if doc
            .matrices
            .iter()
            .any(|matrix| matrix.id == anchor.matrix_id && owns_matrix(doc, &mirror.source, matrix))
        {
            anchor.matrix_id = mirrored_entity_id(mirror, "matrix", &anchor.matrix_id);
            anchor.spread = -anchor.spread;
            anchor.splay = -anchor.splay;
            anchor.offset.x = -anchor.offset.x;
            anchor.rotation = -anchor.rotation;
        } else {
            part.anchor = None;
        }
    }
    part.pose = match state {
        Some(MirrorOverride::CompanionPose(pose)) => *pose,
        _ => crate::reflect::pose(mirror.mapping, part.pose),
    };
    Some(part)
}
