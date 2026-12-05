use crate::{matrix, model::*};

mod adoption;
mod helpers;
mod keys;
mod reflection;
mod spacing;

pub use adoption::{
    EvaluatedPartIndex, adopt_half_frames, evaluated_part, evaluated_part_pose,
    is_member_or_companion, layout_half_offset, part_half_offset, set_pair_gap, stored_part_pose,
};
pub use helpers::{
    axis_mapping, companion_mode, half_offset, implied_gap, pair_gap, partner,
    retune_driven_constraint, validate,
};
pub use keys::{
    AssemblyPlacement, LinkedRemovalFollow, add_local_matrix_exception, assembly_placements,
    edits_alone, is_matrix_key, move_keys, plan_linked_matrix_removal, reconcile_constraint_keys,
    refuse_omitted_storage_edit,
};
pub use reflection::{
    exception_state, omitted, part_correspondence, reflected, refresh_existing, resolve, sync,
};
pub use spacing::{
    DEFAULT_CREATION_GAP_MM, DEFAULT_SPACING_MARGIN_MM, adapt_spacing, part_extent_offsets,
    part_extents_at, proposed_creation_gap,
};

/// The slots both halves still own, paired by slot. A mirror without a physical matrix (an
/// omitted group) pairs by the source shape.
pub fn member_pairs(
    source: &Matrix,
    mirror_id: &str,
    mirror: Option<&Matrix>,
) -> Vec<(String, String)> {
    let mirror_members = mirror.map(matrix::cell_members);
    matrix::cell_members(source)
        .into_iter()
        .filter_map(|(slot, source_id)| {
            Some((
                source_id,
                match &mirror_members {
                    Some(members) => members.get(&slot).cloned()?,
                    None => matrix::member_id(mirror_id, slot.0, slot.1),
                },
            ))
        })
        .collect()
}

/// Part correspondences for explicit member pairs.
pub fn part_correspondences(
    pairs: impl IntoIterator<Item = (String, String)>,
) -> impl Iterator<Item = LayoutLinkPair> {
    pairs
        .into_iter()
        .map(|(source_id, mirror_id)| LayoutLinkPair {
            kind: MirroredItemKind::Part,
            source_id,
            mirror_id,
        })
}

/// A Local Part exception excuses its mirror member from pairing.
fn is_excepted(exceptions: &[MirroredException], mirror_id: &str) -> bool {
    exceptions.iter().any(|exception| {
        exception.kind == MirroredItemKind::Part && exception.mirror_id == mirror_id
    })
}

/// Membership edits maintain explicit identities; admission never repairs them.
pub fn sync_member_pairs(doc: &mut ProjectDoc, matrix_id: &str) -> Result<(), String> {
    for index in 0..doc.layouts.len() {
        let Some(link) = doc.layouts[index].mirror_link.as_ref() else {
            continue;
        };
        let pairs: Vec<_> = link
            .correspondences
            .iter()
            .filter(|record| {
                record.kind == MirroredItemKind::Matrix
                    && (record.source_id == matrix_id || record.mirror_id == matrix_id)
            })
            .cloned()
            .collect();
        if pairs.is_empty() {
            continue;
        }
        let source_index = doc
            .layouts
            .iter()
            .position(|layout| layout.id == link.source_id)
            .ok_or("Linked layout is missing")?;
        let pairs_of_slots: Vec<_> = pairs
            .iter()
            .map(|pair| {
                let source_matrix = matrix::evaluation::logical_matrix(&pair.source_id, doc)?;
                let mirror_matrix = matrix::evaluation::logical_matrix(&pair.mirror_id, doc)?;
                Ok(member_pairs(
                    &source_matrix,
                    &pair.mirror_id,
                    Some(mirror_matrix.as_ref()),
                ))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let Some(mut link) = doc.layouts[index].mirror_link.take() else {
            continue;
        };
        let source = &doc.layouts[source_index];
        let target = &doc.layouts[index];
        link.correspondences.retain(|record| {
            record.kind != MirroredItemKind::Part
                || (helpers::owns_member(doc, source, &record.source_id)
                    && helpers::owns_member(doc, target, &record.mirror_id))
        });
        link.exceptions.retain(|record| {
            record.kind != MirroredItemKind::Part
                || helpers::owns_member(doc, target, &record.mirror_id)
        });
        for slots in pairs_of_slots {
            for (source_id, mirror_id) in slots {
                if is_excepted(&link.exceptions, &mirror_id)
                    || link.correspondences.iter().any(|record| {
                        record.kind == MirroredItemKind::Part
                            && (record.source_id == source_id || record.mirror_id == mirror_id)
                    })
                {
                    continue;
                }
                link.correspondences
                    .extend(part_correspondences([(source_id, mirror_id)]));
            }
        }
        doc.layouts[index].mirror_link = Some(link);
    }
    Ok(())
}

pub fn set_detached_part_rotation(
    doc: &mut ProjectDoc,
    part_id: &str,
    rotation: f64,
) -> Result<Vec<String>, String> {
    if !rotation.is_finite() {
        return Err("Part rotation must be finite".into());
    }
    let index = doc
        .parts
        .iter()
        .position(|part| part.id == part_id)
        .ok_or_else(|| format!("Unknown part {part_id}"))?;
    if doc.parts[index].locked == Some(true) {
        return Err(format!("Part {part_id} is locked"));
    }
    if is_member_or_companion(doc, part_id) {
        return Err(format!(
            "Part {part_id} follows its matrix and cannot rotate"
        ));
    }
    if doc.parts[index].anchor.is_some() {
        return Err(format!(
            "Part {part_id} is anchored; use SetPartAnchorValues"
        ));
    }
    if doc.constraint_driving_part(part_id)?.is_some() {
        return Err(format!(
            "Part {part_id} is driven by a constraint and cannot rotate"
        ));
    }
    doc.parts[index].pose.rotation = rotation;
    Ok(vec![part_id.into()])
}

pub fn remove_matrix(doc: &mut ProjectDoc, matrix_id: &str) {
    doc.layouts
        .retain(|layout| layout.matrix_ids != [matrix_id]);
    for layout in &mut doc.layouts {
        layout.matrix_ids.retain(|id| id != matrix_id);
    }
}

#[cfg(test)]
mod reflection_tests {
    use super::*;
    use boardstudio_model::mechanical::pair;

    fn matrix_with_companion() -> Matrix {
        serde_json::from_value(serde_json::json!({
            "id": "source", "rows": 1, "columns": 1, "pitch": {"x": 19, "y": 19},
            "origin": {"x": 10, "y": 5}, "rotation": 20, "definitionId": "key", "partIds": [],
            "cells": [{"row": 0, "column": 0, "enabled": true, "rotation": 15,
                "assemblies": [{"id": "diode", "definitionId": "d", "offset": {"x": 3, "y": 4}, "rotation": 30}]}]
        }))
        .unwrap()
    }

    fn empty_target() -> Matrix {
        let mut target = matrix_with_companion();
        target.id = "target".into();
        target.cells.clear();
        target
    }

    #[test]
    fn a_vertical_axis_reflects_the_origin_turns_and_companions() {
        let reflected = reflected(
            &matrix_with_companion(),
            &empty_target(),
            axis_mapping(50.0),
            true,
            false,
        )
        .unwrap();
        assert_eq!(reflected.origin, Vec2 { x: 90.0, y: 5.0 });
        assert_eq!(reflected.rotation, Some(-20.0));
        assert_eq!(reflected.mirror, Some(Mirror::X));
        let cell = &reflected.cells[0];
        assert_eq!(cell.rotation, Some(15.0));
        assert_eq!(cell.assemblies[0].offset, Vec2 { x: -3.0, y: 4.0 });
        assert_eq!(cell.assemblies[0].rotation, Some(-30.0));
    }

    #[test]
    fn a_rotated_map_turns_the_matrix_heading_once_and_leaves_relative_values_alone() {
        let mapping = Pose2 {
            at: Vec2 { x: 100.0, y: 10.0 },
            rotation: 40.0,
        };
        let reflected = reflected(
            &matrix_with_companion(),
            &empty_target(),
            mapping,
            true,
            false,
        )
        .unwrap();
        // The origin goes through the map and the heading is `rotation - angle`.
        let expected = pair::forward(mapping, Vec2 { x: 10.0, y: 5.0 });
        assert_eq!(reflected.origin, expected);
        assert_eq!(reflected.rotation, Some(20.0));
        // The cell turn and the companion are relative to that frame and to the part, which
        // already carry the pair rotation: only their handedness flips.
        let cell = &reflected.cells[0];
        assert_eq!(cell.rotation, Some(15.0));
        assert_eq!(cell.assemblies[0].offset, Vec2 { x: -3.0, y: 4.0 });
        assert_eq!(cell.assemblies[0].rotation, Some(-30.0));
    }

    fn part(id: &str, anchored: bool, locked: Option<bool>) -> Part {
        Part {
            id: id.into(),
            definition_id: "switch".into(),
            reference: id.into(),
            pose: Pose2 {
                at: Vec2 { x: 10.0, y: 0.0 },
                rotation: 0.0,
            },
            side: Side::Front,
            anchor: anchored.then(|| PartAnchor {
                matrix_id: "m".into(),
                ..Default::default()
            }),
            keycap: None,
            outline: None,
            locked,
            properties: None,
            generator_parameters: None,
        }
    }

    #[test]
    fn retune_driven_constraint_handles_unconstrained_offset_and_mirror_refusal() {
        let mut doc = ProjectDoc::empty("retune", "Retune");
        doc.parts.push(part("src", false, None));
        doc.parts.push(part("dst", false, None));
        let zero_pose = Pose2 {
            at: Vec2::default(),
            rotation: 0.0,
        };
        assert!(!retune_driven_constraint(&mut doc, "missing", zero_pose, None).unwrap());
        assert!(!retune_driven_constraint(&mut doc, "dst", zero_pose, None).unwrap());
        doc.constraints.push(Constraint::Offset {
            id: "off".into(),
            source_part_id: "src".into(),
            target_part_id: "dst".into(),
            offset: Vec2::default(),
            rotation: 0.0,
        });
        assert!(
            retune_driven_constraint(
                &mut doc,
                "dst",
                Pose2 {
                    at: Vec2 { x: 15.0, y: 3.0 },
                    rotation: 0.0,
                },
                None,
            )
            .unwrap()
        );
        doc.constraints[0] = Constraint::Mirror {
            id: "mir".into(),
            source_part_id: "src".into(),
            target_part_id: "dst".into(),
            axis: MirrorAxis::Vertical,
            coordinate: 0.0,
        };
        let err = retune_driven_constraint(&mut doc, "dst", zero_pose, None).unwrap_err();
        assert!(err.contains("mirror"), "{err}");
    }

    #[test]
    fn set_detached_part_rotation_updates_independent_part_and_refuses_invalid_targets() {
        let mut doc = ProjectDoc::empty("rot", "Rot");
        doc.matrices.push(Matrix {
            id: "m".into(),
            name: None,
            rows: 1,
            columns: 1,
            pitch: Vec2 { x: 19.0, y: 19.0 },
            origin: Vec2::default(),
            definition_id: "switch".into(),
            part_ids: vec!["matrix/m/r0c0".into()],
            board_id: None,
            mirror: None,
            rotation: None,
            edge_gap: None,
            diode_direction: None,
            row_layout: vec![],
            column_layout: vec![],
            anchor: None,
            cells: vec![],
        });
        doc.parts = vec![
            part("free", false, None),
            part("locked", false, Some(true)),
            part("anchored", true, None),
            part("driven", false, None),
            part("matrix/m/r0c0", false, None),
        ];
        doc.constraints.push(Constraint::Offset {
            id: "c".into(),
            source_part_id: "free".into(),
            target_part_id: "driven".into(),
            offset: Vec2::default(),
            rotation: 0.0,
        });

        assert_eq!(
            set_detached_part_rotation(&mut doc, "free", 45.0).unwrap(),
            vec!["free"]
        );
        assert_eq!(doc.parts[0].pose.rotation, 45.0);

        for (id, rotation) in [
            ("free", f64::NAN),
            ("missing", 10.0),
            ("locked", 10.0),
            ("matrix/m/r0c0", 10.0),
            ("anchored", 10.0),
            ("driven", 10.0),
        ] {
            assert!(
                set_detached_part_rotation(&mut doc, id, rotation).is_err(),
                "expected refusal for ({id}, {rotation})"
            );
        }
    }
}
