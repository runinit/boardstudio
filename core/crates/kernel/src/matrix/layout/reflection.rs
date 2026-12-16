//! Matrix reflection for evaluation and creation, and authored pose refresh.

use super::helpers::{companion_mode, validate};
use crate::{matrix, model::*};
use boardstudio_model::mechanical::pair;
use std::collections::BTreeMap;

/// A companion's offset and turn are relative to its part, so the reflection only flips their
/// handedness. The pair rotation is carried once, by the part's own heading.
pub(super) fn reflected_companion(mut assembly: MatrixAssembly) -> MatrixAssembly {
    assembly.offset.x = -assembly.offset.x;
    assembly.rotation = assembly.rotation.map(|rotation| -rotation);
    assembly
}

pub(super) fn reflected_mirror(source: &Matrix) -> Result<Mirror, String> {
    // The pair uses a vertical reflection of the local None/X frames.
    match source.mirror {
        Some(Mirror::Y) => {
            Err("Unlink the halves before changing to a horizontal matrix mirror".into())
        }
        Some(Mirror::X) => Ok(Mirror::None),
        _ => Ok(Mirror::X),
    }
}

/// Reflects `source` through a pair's `mapping` onto `target`, which keeps its identity, board and
/// part ids. Layout records and all key values copy unchanged; the kernel's local mirror
/// reflects the whole local heading once. Companions retain their separate part-local
/// placement rule. Anchored Origin/Rotation are relative, not reflected world points.
pub fn reflected(
    source: &Matrix,
    target: &Matrix,
    mapping: Pose2,
    local_companions: bool,
) -> Result<Matrix, String> {
    let mirror = reflected_mirror(source)?;
    let mut result = target.clone();
    result.rows = source.rows;
    result.columns = source.columns;
    result.pitch = source.pitch;
    result.edge_gap = source.edge_gap;
    result.mirror = Some(mirror);
    result.diode_direction = source.diode_direction;
    result.row_layout = source.row_layout.clone();
    result.column_layout = source.column_layout.clone();
    result.anchor = source.anchor.clone();
    if let Some(anchor) = &mut result.anchor {
        // Relative Origin X and Rotation negate; Y stays. When the receiver
        // already carries a mapped anchor (Omitted logical matrices), keep
        // it so evaluation follows the target half.
        if let Some(mapped) = target.anchor.as_ref().map(|a| a.matrix_id.clone()) {
            anchor.matrix_id = mapped;
        }
        result.origin = Vec2 {
            x: -source.origin.x,
            y: source.origin.y,
        };
        result.rotation = source.rotation.map(|r| -r);
    } else {
        result.origin = pair::forward(mapping, source.origin);
        result.rotation = if source.rotation.is_some() || mapping.rotation != 0.0 {
            Some(pair::forward_angle(mapping, source.rotation.unwrap_or(0.0)))
        } else {
            None
        };
    }
    let source_cells: BTreeMap<_, _> = source
        .cells
        .iter()
        .map(|cell| ((cell.row, cell.column), cell))
        .collect();
    let mut cells: BTreeMap<_, _> = target
        .cells
        .iter()
        .filter(|cell| cell.row < source.rows && cell.column < source.columns)
        .map(|cell| ((cell.row, cell.column), cell.clone()))
        .collect();
    let local_preset = target.cells.iter().find(|cell| {
        cell.assemblies_local == Some(true)
            && cell.definition_id.as_deref() == Some(target.definition_id.as_str())
            && cell
                .variant
                .as_deref()
                .is_some_and(|variant| variant.starts_with("preset/"))
    });
    for (coordinate, source_cell) in &source_cells {
        cells.entry(*coordinate).or_insert_with(|| {
            // New keys inherit this half's saved hardware, not the other half's
            // local companion assignments. Existing per-key overrides stay intact.
            if (source_cell.row >= target.rows || source_cell.column >= target.columns)
                && let Some(template) = local_preset
            {
                return MatrixCell {
                    row: source_cell.row,
                    column: source_cell.column,
                    enabled: true,
                    offset: None,
                    rotation: None,
                    ..template.clone()
                };
            }
            matrix::default_cell(source_cell.row, source_cell.column)
        });
    }
    for (coordinate, cell) in &mut cells {
        let source_cell = source_cells.get(coordinate);
        cell.enabled = source_cell.is_none_or(|cell| cell.enabled);
        cell.deleted = source_cell.is_some_and(|cell| cell.deleted);
        cell.offset = source_cell.and_then(|cell| cell.offset);
        // Cell turns and companion offsets are relative to the matrix frame and to the part, which
        // already carry the pair rotation, so only their handedness flips here.
        cell.rotation = source_cell.and_then(|cell| cell.rotation);
        cell.shift = source_cell.and_then(|cell| cell.shift);
        cell.bend = source_cell.and_then(|cell| cell.bend);
        // Preserve target-local companions. Copy source-local ones only when requested.
        if cell.assemblies_local != Some(true)
            && (local_companions
                || !source_cell.is_some_and(|cell| cell.assemblies_local == Some(true)))
        {
            cell.definition_id = source_cell.and_then(|cell| cell.definition_id.clone());
            cell.variant = source_cell.and_then(|cell| cell.variant.clone());
            cell.assemblies = source_cell
                .map(|cell| {
                    cell.assemblies
                        .iter()
                        .cloned()
                        .map(reflected_companion)
                        .collect()
                })
                .unwrap_or_default();
            cell.assemblies_local = if local_companions {
                source_cell.and_then(|cell| cell.assemblies_local)
            } else {
                None
            };
        }
    }
    result.cells = cells.into_values().collect();
    Ok(result)
}

pub fn resolve(doc: &mut ProjectDoc) -> Result<(), String> {
    validate(doc)?;
    for matrix in &doc.matrices {
        matrix::valid_projection_matrix(matrix)?;
        if matrix.anchor.is_some() {
            matrix::evaluated(matrix, doc)?;
        }
    }
    refresh_existing(doc)?;
    Ok(())
}

pub fn refresh_existing(doc: &mut ProjectDoc) -> Result<Vec<String>, String> {
    let refresh = |doc: &mut ProjectDoc| {
        for index in matrix::evaluation::order(doc)? {
            let matrix = &doc.matrices[index];
            let evaluated = matrix::evaluated(matrix, doc)?;
            let mut poses = BTreeMap::new();
            for geometry in &evaluated.cells {
                let id = matrix::member_id(&matrix.id, geometry.row as u32, geometry.column as u32);
                if exception_state(doc, MirroredItemKind::Part, &id)
                    == Some(MirroredExceptionState::Local)
                {
                    continue;
                }
                poses.insert(id.clone(), geometry.pose);
                if let Some(cell) = matrix.cells.iter().find(|cell| {
                    cell.row == geometry.row as u32 && cell.column == geometry.column as u32
                }) {
                    for assembly in &cell.assemblies {
                        let id = matrix::companion_id(&id, &assembly.id);
                        if matches!(companion_mode(doc, &id), MatrixCompanionMode::Follows) {
                            poses.insert(id, matrix::companion_pose(geometry.pose, assembly));
                        }
                    }
                }
            }
            for part in &mut doc.parts {
                if let Some(pose) = poses.get(&part.id)
                    && !matrix::overridden(part)
                {
                    part.pose = *pose;
                }
            }
        }
        Ok(vec![])
    };
    if doc
        .matrices
        .iter()
        .flat_map(|matrix| &matrix.cells)
        .any(|cell| !cell.assemblies.is_empty())
    {
        matrix::placement::carrying_authored_companions(
            doc,
            matrix::placement::Reported::PreserveEditReport,
            refresh,
        )
    } else {
        // Refresh only writes poses. Without assembly declarations it cannot
        // introduce a companion that needs the pre-refresh snapshot.
        refresh(doc)
    }
}

pub fn exception_state(
    doc: &ProjectDoc,
    kind: MirroredItemKind,
    id: &str,
) -> Option<MirroredExceptionState> {
    boardstudio_model::mirrored_half::derived_override_state(doc, kind, id)
}

pub fn part_correspondence(_doc: &ProjectDoc, _part_id: &str) -> Option<(String, LayoutLinkPair)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board(id: &str, part_ids: Vec<&str>) -> Board {
        Board {
            id: id.into(),
            name: id.into(),
            outline_ids: vec![],
            part_ids: part_ids.into_iter().map(str::to_owned).collect(),
            net_ids: vec![],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        }
    }

    fn part(id: &str, x: f64, y: f64) -> Part {
        Part {
            id: id.into(),
            definition_id: "switch".into(),
            reference: id.into(),
            pose: Pose2 {
                at: Vec2 { x, y },
                rotation: 0.0,
            },
            side: Side::Front,
            anchor: None,
            keycap: None,
            outline: None,
            locked: None,
            properties: None,
            generator_parameters: None,
        }
    }

    fn matrix(
        id: &str,
        origin_x: f64,
        mirror: Option<Mirror>,
        cell_offset_x: Option<f64>,
    ) -> Matrix {
        Matrix {
            id: id.into(),
            name: None,
            rows: 1,
            columns: 1,
            pitch: Vec2 { x: 19.0, y: 19.0 },
            origin: Vec2 {
                x: origin_x,
                y: 0.0,
            },
            definition_id: "switch".into(),
            part_ids: vec![
                format!("matrix/{id}/r0c0"),
                format!("matrix/{id}/r0c0/diode"),
            ],
            board_id: Some("board".into()),
            mirror,
            rotation: None,
            edge_gap: None,
            diode_direction: None,
            row_layout: vec![],
            column_layout: vec![],
            anchor: None,
            cells: vec![MatrixCell {
                row: 0,
                column: 0,
                enabled: true,
                deleted: false,
                shift: None,
                bend: None,
                definition_id: None,
                variant: None,
                offset: cell_offset_x.map(|x| Vec2 { x, y: 0.0 }),
                rotation: None,
                assemblies: vec![MatrixAssembly {
                    id: "diode".into(),
                    definition_id: "diode".into(),
                    offset: Vec2 { x: 2.0, y: 5.0 },
                    rotation: Some(15.0),
                    side: None,
                }],
                assemblies_local: None,
            }],
        }
    }

    fn synced_doc() -> ProjectDoc {
        let mut doc = ProjectDoc::empty("reflect", "Reflect");
        use boardstudio_model::mirrored_half::{
            MirrorDestination, MirroredPair, mirrored_matrix_id,
        };
        let right = mirrored_matrix_id("pair", "left_m");
        let key = matrix::member_id(&right, 0, 0);
        let diode = matrix::companion_id(&key, "diode");
        doc.boards.push(board(
            "board",
            vec![
                "matrix/left_m/r0c0",
                "matrix/left_m/r0c0/diode",
                &key,
                &diode,
            ],
        ));
        doc.matrices = vec![
            matrix("left_m", 10.0, None, Some(3.0)),
            matrix(&right, 90.0, Some(Mirror::X), Some(9.0)),
        ];
        doc.parts = vec![
            part("matrix/left_m/r0c0", 13.0, 0.0),
            part("matrix/left_m/r0c0/diode", 15.0, 5.0),
            part(&key, 81.0, 0.0),
            part(&diode, 79.0, 5.0),
        ];
        doc.layouts = vec![
            Layout {
                id: "left".into(),
                name: "Left".into(),
                board_id: "board".into(),
                matrix_ids: vec!["left_m".into()],
                part_ids: vec![],
                mirror_link: None,
            },
            Layout {
                id: "right".into(),
                name: "Right".into(),
                board_id: "board".into(),
                matrix_ids: vec![right],
                part_ids: vec![],
                mirror_link: None,
            },
        ];
        doc.mirrored_pairs.push(MirroredPair {
            id: "pair".into(),
            source: MirrorDestination::SameBoardLayout("left".into()),
            destination: MirrorDestination::SameBoardLayout("right".into()),
            mapping: super::super::axis_mapping(50.0),
            overrides: vec![],
        });
        doc
    }

    #[test]
    fn refresh_existing_updates_following_members_and_preserves_local_and_overridden() {
        let mut doc = synced_doc();
        doc.parts[0].pose.at = Vec2 { x: 999.0, y: 999.0 };
        doc.parts[2].pose.at = Vec2 { x: 777.0, y: 777.0 };
        doc.parts[3].properties = Some(BTreeMap::from([(
            matrix::OVERRIDE.into(),
            serde_json::json!(1),
        )]));
        doc.parts[3].pose.at = Vec2 { x: 555.0, y: 555.0 };
        use boardstudio_model::mirrored_half::{MirrorOverride, PartOverride};
        doc.mirrored_pairs[0].overrides.push(PartOverride {
            source_id: doc.parts[0].id.clone(),
            state: MirrorOverride::Local(Box::new(doc.parts[2].clone())),
        });

        refresh_existing(&mut doc).unwrap();

        assert_ne!(doc.parts[0].pose.at, Vec2 { x: 999.0, y: 999.0 });
        assert_eq!(doc.parts[2].pose.at, Vec2 { x: 777.0, y: 777.0 });
        assert_eq!(doc.parts[3].pose.at, Vec2 { x: 555.0, y: 555.0 });
    }
}
