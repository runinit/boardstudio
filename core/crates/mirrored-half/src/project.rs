use std::collections::{BTreeMap, BTreeSet};

use crate::model::{Part, ProjectDoc};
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

pub fn project_document(canonical: &ProjectDoc) -> ResolvedDoc {
    let mut geometry = canonical.clone();
    let mut targets_by_source = BTreeMap::<String, Vec<String>>::new();
    let parts: BTreeMap<_, _> = canonical
        .parts
        .iter()
        .map(|part| (part.id.as_str(), part))
        .collect();

    for mirror in &canonical.mirrored_pairs {
        let Some(sources) = members(canonical, &mirror.source) else {
            continue;
        };
        let matrices: Vec<_> = canonical
            .matrices
            .iter()
            .filter(|matrix| owns_matrix(canonical, &mirror.source, matrix))
            .collect();
        let sources: BTreeSet<_> = sources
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

        let board_id = match &mirror.destination {
            MirrorDestination::SecondBoard(board_id) => board_id,
            MirrorDestination::SameBoardLayout(layout_id) => {
                let Some(layout) = geometry
                    .layouts
                    .iter_mut()
                    .find(|layout| &layout.id == layout_id)
                else {
                    continue;
                };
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
                for matrix in &matrices {
                    let id = mirrored_entity_id(mirror, "matrix", &matrix.id);
                    if !layout.matrix_ids.contains(&id) {
                        layout.matrix_ids.push(id);
                    }
                }
                &layout.board_id
            }
        };
        if let Some(board) = geometry
            .boards
            .iter_mut()
            .find(|board| &board.id == board_id)
        {
            for part in &projected {
                if !board.part_ids.contains(&part.id) {
                    board.part_ids.push(part.id.clone());
                }
            }
            if matches!(mirror.destination, MirrorDestination::SameBoardLayout(_)) {
                for feature in &mut geometry.outline {
                    if board.outline_ids.iter().any(|id| id == feature.id())
                        && let crate::model::OutlineFeature::PartEnvelope { part_ids, .. } = feature
                    {
                        let additions: Vec<_> = part_ids
                            .iter()
                            .filter_map(|source_id| ids.get(source_id.as_str()))
                            .filter(|target_id| !part_ids.contains(target_id))
                            .cloned()
                            .collect();
                        part_ids.extend(additions);
                    }
                }
            }
            if let Some(keycaps) = &mut geometry.keycaps {
                for (source_id, target_id) in &ids {
                    if let Some(settings) = keycaps.keys.get(*source_id).cloned() {
                        keycaps.keys.entry(target_id.clone()).or_insert(settings);
                    }
                }
                for matrix in &matrices {
                    if let Some(settings) = keycaps.matrices.get(&matrix.id).cloned() {
                        keycaps
                            .matrices
                            .entry(mirrored_entity_id(mirror, "matrix", &matrix.id))
                            .or_insert(settings);
                    }
                }
            }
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
                        if !board.net_ids.contains(&net.id) {
                            board.net_ids.push(net.id.clone());
                        }
                        if !geometry.nets.iter().any(|item| item.id == net.id) {
                            geometry.nets.push(net);
                        }
                    }
                    MirrorDestination::SameBoardLayout(_) => {
                        if let Some(net) =
                            geometry.nets.iter_mut().find(|net| net.id == source_net.id)
                        {
                            for pin in pins {
                                if !net.pins.contains(&pin) {
                                    net.pins.push(pin);
                                }
                            }
                        }
                    }
                }
            }
            if let MirrorDestination::SecondBoard(source_board) = &mirror.source
                && let Some(source_board) = canonical
                    .boards
                    .iter()
                    .find(|board| &board.id == source_board)
            {
                if let (Some(authored), Some(resolved)) =
                    (&canonical.hardware, &mut geometry.hardware)
                {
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
                        .filter(|item| item.board_id == *board_id)
                    {
                        if let Some(config) = authored_config {
                            instance.mechanical =
                                Some(crate::reflect::mechanical(mirror, config, board_id));
                        }
                        if let Some(source) = source_instance {
                            instance.controller_part_id = source
                                .controller_part_id
                                .as_ref()
                                .and_then(|id| ids.get(id.as_str()).cloned());
                        }
                    }
                    if !authored
                        .boards
                        .iter()
                        .any(|item| item.board_id == *board_id)
                        && let Some(source) = authored
                            .boards
                            .iter()
                            .find(|item| item.board_id == source_board.id)
                    {
                        let mut target = source.clone();
                        target.board_id.clone_from(board_id);
                        target.controller_part_id = source
                            .controller_part_id
                            .as_ref()
                            .and_then(|id| ids.get(id.as_str()).cloned());
                        target.key_bindings = source
                            .key_bindings
                            .iter()
                            .filter_map(|(id, value)| {
                                Some((ids.get(id.as_str())?.clone(), value.clone()))
                            })
                            .collect();
                        target.protected_handoff = None;
                        resolved.boards.push(target);
                    }
                }
                if let Some(keycaps) = &mut geometry.keycaps
                    && let Some(settings) = keycaps.boards.get(&source_board.id).cloned()
                {
                    keycaps.boards.entry(board_id.clone()).or_insert(settings);
                }
                for module in canonical
                    .modules
                    .iter()
                    .filter(|module| module.host_board_id == source_board.id)
                {
                    let mut projected = module.clone();
                    projected.id = mirrored_entity_id(mirror, "module", &module.id);
                    projected.host_board_id.clone_from(board_id);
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
                for feature in canonical
                    .outline
                    .iter()
                    .filter(|feature| source_board.outline_ids.iter().any(|id| id == feature.id()))
                {
                    if let Some(feature) = crate::reflect::outline(mirror, feature, &ids) {
                        let id = feature.id().to_owned();
                        if !board.outline_ids.contains(&id) {
                            board.outline_ids.push(id.clone());
                        }
                        if !geometry.outline.iter().any(|item| item.id() == id) {
                            geometry.outline.push(feature);
                        }
                    }
                }
            }
            for part in projected {
                if !geometry.parts.iter().any(|item| item.id == part.id) {
                    geometry.parts.push(part);
                }
            }
        }
    }
    ResolvedDoc {
        geometry,
        targets_by_source,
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
        if doc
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
