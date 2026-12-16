//! Matrix reflection for evaluation and creation, and authored pose refresh.

use super::helpers::{companion_mode, half_offset, validate};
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

/// Reflects `source` through a pair's `mapping` onto `target`, which keeps its identity, board and
/// part ids. Layout records and all key values copy unchanged; the kernel's local mirror
/// reflects the whole local heading once. Companions retain their separate part-local
/// placement rule. Anchored Origin/Rotation are relative, not reflected world points.
///
/// With `half_frame`, both origins are already half-local: the mirror keeps the
/// negated half-frame Origin/Rotation instead of a board-space reflection, so a
/// later Split gap change moves the evaluated halves without rewriting storage.
pub fn reflected(
    source: &Matrix,
    target: &Matrix,
    mapping: Pose2,
    local_companions: bool,
    half_frame: bool,
) -> Result<Matrix, String> {
    // The pair uses a vertical reflection of the local None/X frames.
    // Switching to a horizontal local frame requires an independent layout.
    if source.mirror == Some(Mirror::Y) {
        return Err("Unlink the halves before changing to a horizontal matrix mirror".into());
    }
    let mut result = target.clone();
    result.rows = source.rows;
    result.columns = source.columns;
    result.pitch = source.pitch;
    result.edge_gap = source.edge_gap;
    if half_frame || source.anchor.is_some() {
        // Half-frame and anchored origins share one rule: relative X negates.
        result.origin = Vec2 {
            x: -source.origin.x,
            y: source.origin.y,
        };
        result.rotation = source.rotation.map(|rotation| -rotation);
    } else {
        result.origin = pair::forward(mapping, source.origin);
        result.rotation = if source.rotation.is_some() || mapping.rotation != 0.0 {
            Some(pair::forward_angle(mapping, source.rotation.unwrap_or(0.0)))
        } else {
            None
        };
    }
    result.mirror = Some(if source.mirror == Some(Mirror::X) {
        Mirror::None
    } else {
        Mirror::X
    });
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
        // A sync keeps the other half's local companions; a new half copies them, since it has none.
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
        // World evaluation repeats the validated projection unless the document
        // contributes an anchor context or a half-frame offset.
        if matrix.anchor.is_some() || half_offset(doc, &matrix.id).is_some() {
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
    doc.layouts
        .iter()
        .filter_map(|layout| layout.mirror_link.as_ref())
        .flat_map(|link| &link.exceptions)
        .find(|exception| exception.kind == kind && exception.mirror_id == id)
        .map(|exception| exception.state)
        .or_else(|| boardstudio_model::mirrored_half::derived_override_state(doc, kind, id))
}

pub fn omitted(doc: &ProjectDoc, matrix_id: &str, key_id: &str) -> bool {
    // Native reconciliation owns its staged membership plan; filter same-board overlays here.
    let state = |kind, id: &str| {
        doc.layouts
            .iter()
            .filter_map(|layout| layout.mirror_link.as_ref())
            .flat_map(|link| &link.exceptions)
            .find(|exception| exception.kind == kind && exception.mirror_id == id)
            .map(|exception| exception.state)
    };
    state(MirroredItemKind::Part, key_id).or_else(|| state(MirroredItemKind::Matrix, matrix_id))
        == Some(MirroredExceptionState::Omitted)
}

/// Ticket 12: the Part correspondence naming `part_id` on a same-board
/// mirror link, with the carrier layout id. Either copy carries the link: the
/// correspondence is the shared record while both copies exist; its absence
/// means the part is local to its half.
/// Ticket 12: the live Part correspondence naming `part_id` on a same-board
/// mirrored pair, with the carrier layout id. The Inspector toggle and the
/// mirror-side edit path both resolve through here; the hardware-halves store
/// belongs to the two-board flow and never carries these records.
pub fn part_correspondence(doc: &ProjectDoc, part_id: &str) -> Option<(String, LayoutLinkPair)> {
    for layout in &doc.layouts {
        if let Some(link) = layout.mirror_link.as_ref()
            && let Some(record) = link.correspondences.iter().find(|record| {
                record.kind == MirroredItemKind::Part
                    && (record.source_id == part_id || record.mirror_id == part_id)
            })
        {
            return Some((layout.id.clone(), record.clone()));
        }
    }
    None
}

/// Whether `definition_id` names a controller: controllers keep the plain
/// reflected heading so both halves share the world rotation.
/// Ticket 12: evaluation offset of a layout record: the split axis offset by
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
        doc.definitions = vec![
            PartDefinition {
                id: "switch".into(),
                name: "Switch".into(),
                kind: PartKind::Switch,
                hardware_profile: None,
                input_profile: None,
                mechanical_profile: None,
                port_interfaces: vec![],
                mounting_tabs: vec![],
                top_interfaces: vec![],
                keycap: None,
                envelope_source: None,
                kicad_source: None,
                terminals: Default::default(),
                matrix_terminals: None,
                envelope_notice: None,
                courtyard: vec![],
                pads: vec![],
                models: None,
                generator: None,
            },
            PartDefinition {
                id: "diode".into(),
                name: "Diode".into(),
                kind: PartKind::Passive,
                hardware_profile: None,
                input_profile: None,
                mechanical_profile: None,
                port_interfaces: vec![],
                mounting_tabs: vec![],
                top_interfaces: vec![],
                keycap: None,
                envelope_source: None,
                kicad_source: None,
                terminals: Default::default(),
                matrix_terminals: None,
                envelope_notice: None,
                courtyard: vec![],
                pads: vec![],
                models: None,
                generator: None,
            },
        ];
        doc.boards.push(board(
            "board",
            vec![
                "matrix/left_m/r0c0",
                "matrix/left_m/r0c0/diode",
                "matrix/right_m/r0c0",
                "matrix/right_m/r0c0/diode",
            ],
        ));
        doc.matrices = vec![
            matrix("left_m", 10.0, None, Some(3.0)),
            matrix("right_m", 90.0, Some(Mirror::X), Some(9.0)),
        ];
        doc.parts = vec![
            part("matrix/left_m/r0c0", 13.0, 0.0),
            part("matrix/left_m/r0c0/diode", 15.0, 5.0),
            part("matrix/right_m/r0c0", 81.0, 0.0),
            part("matrix/right_m/r0c0/diode", 79.0, 5.0),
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
                matrix_ids: vec!["right_m".into()],
                part_ids: vec![],
                mirror_link: Some(LayoutMirrorLink {
                    source_id: "left".into(),
                    axis_x: 50.0,
                    split_gap: None,
                    spacing: None,
                    correspondences: vec![LayoutLinkPair {
                        kind: MirroredItemKind::Matrix,
                        source_id: "left_m".into(),
                        mirror_id: "right_m".into(),
                    }],
                    exceptions: vec![],
                }),
            },
        ];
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
        doc.layouts[1]
            .mirror_link
            .as_mut()
            .unwrap()
            .exceptions
            .push(MirroredException {
                kind: MirroredItemKind::Part,
                mirror_id: "matrix/right_m/r0c0".into(),
                state: MirroredExceptionState::Local,
            });

        refresh_existing(&mut doc).unwrap();

        assert_ne!(doc.parts[0].pose.at, Vec2 { x: 999.0, y: 999.0 });
        assert_eq!(doc.parts[2].pose.at, Vec2 { x: 777.0, y: 777.0 });
        assert_eq!(doc.parts[3].pose.at, Vec2 { x: 555.0, y: 555.0 });
    }
}
