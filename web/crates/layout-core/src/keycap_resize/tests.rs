//! Table-driven coverage for the key-size planner.
//!
//! Overlap queries run as a case table over shared envelope fixtures; reflow
//! plans share one `plan_for` runner and one single-column fixture so the tall,
//! assembly, and history variants assert the same derivation without repeating
//! their document, scene, and placement setup.
use super::*;
use boardstudio_model::model::{
    Board, EditCommand, EditOperation, EditPhase, Layout, MatrixAssembly, MatrixCell,
    MatrixColumnBasis, MatrixSceneCell, Mirror, Part, Pose2, Side,
};

/// The diode/LED membership the assembly variants share. The history seam
/// replays rotated back-side assemblies; the planner variant is unrotated.
fn assembly_parts(history: bool) -> Vec<MatrixAssembly> {
    ["diode", "led"]
        .into_iter()
        .map(|id| MatrixAssembly {
            id: id.into(),
            definition_id: "switch".into(),
            offset: point(3.0, 4.0),
            rotation: history.then_some(17.0),
            side: history.then_some(Side::Back),
        })
        .collect()
}

fn point(x: f64, y: f64) -> Vec2 {
    Vec2 { x, y }
}

fn part(id: &str, x: f64) -> Part {
    Part {
        keycap: Some(point(18.0, 18.0)),
        outline: None,
        id: id.into(),
        definition_id: "switch".into(),
        reference: id.into(),
        pose: Pose2 {
            at: point(x, 0.0),
            rotation: 0.0,
        },
        side: Side::Front,
        anchor: None,
        locked: None,
        properties: None,
        generator_parameters: None,
    }
}

fn matrix() -> Matrix {
    Matrix {
        id: "m".into(),
        name: Some("Keys".into()),
        rows: 1,
        columns: 3,
        pitch: point(19.0, 19.0),
        origin: point(0.0, 0.0),
        definition_id: "switch".into(),
        part_ids: vec!["a".into(), "b".into(), "c".into()],
        board_id: Some("board".into()),
        mirror: None,
        rotation: None,
        edge_gap: Some(point(1.0, 1.0)),
        diode_direction: None,
        row_layout: vec![],
        column_layout: vec![],
        anchor: None,
        cells: vec![0, 1, 2]
            .into_iter()
            .map(|column| MatrixCell {
                shift: None,
                bend: None,
                deleted: false,
                row: 0,
                column,
                enabled: true,
                definition_id: None,
                variant: None,
                offset: None,
                rotation: None,
                assemblies: vec![],
                assemblies_local: None,
            })
            .collect(),
    }
}

fn document(matrix: &Matrix) -> ProjectDoc {
    let mut document = ProjectDoc::empty("project", "Test");
    document.revision = 6;
    document.parts = vec![part("a", 0.0), part("b", 19.0), part("c", 38.0)];
    document.matrices = vec![matrix.clone()];
    document.boards = vec![Board {
        id: "board".into(),
        name: "Board".into(),
        outline_ids: vec![],
        part_ids: matrix.part_ids.clone(),
        net_ids: vec![],
        thickness: 1.6,
        traces: vec![],
        vias: vec![],
    }];
    document
}

fn scene_cell(row: u32, column: u32, member: &str, at: Vec2) -> MatrixSceneCell {
    MatrixSceneCell {
        shift_frame: Default::default(),
        offset_frame: Default::default(),
        row_shift: Default::default(),
        key_shift: Default::default(),
        row_bend: 0.0,
        key_bend: 0.0,
        cumulative_shift: Default::default(),
        cumulative_bend: 0.0,
        row,
        column,
        enabled: true,
        member_id: Some(member.into()),
        pose: Pose2 { at, rotation: 0.0 },
    }
}

fn column_basis(column: u32) -> MatrixColumnBasis {
    MatrixColumnBasis {
        base: Default::default(),
        rotation: 0.0,
        relative_origin: Default::default(),
        spread_axis: None,
        column,
        splay_origin: point(0.0, 0.0),
        splay_angle: 0.0,
        custom_origin: false,
        axis_x: point(1.0, 0.0),
        axis_y: point(0.0, 1.0),
        stagger_axis: point(0.0, 1.0),
    }
}

fn scene() -> MatrixScene {
    MatrixScene {
        matrix_id: "m".into(),
        cells: (0..3)
            .map(|column| {
                scene_cell(
                    0,
                    column,
                    ["a", "b", "c"][column as usize],
                    point(column as f64 * 19.0, 0.0),
                )
            })
            .collect(),
        columns: (0..3).map(column_basis).collect(),
        companions: vec![],
    }
}

fn placements_along(vertical: bool) -> Vec<KeycapPlacement> {
    ["a", "b", "c"]
        .into_iter()
        .enumerate()
        .map(|(index, id)| {
            let (row, column, at) = if vertical {
                (index as u32, 0, point(0.0, index as f64 * 19.0))
            } else {
                (0, index as u32, point(index as f64 * 19.0, 0.0))
            };
            KeycapPlacement {
                id: id.into(),
                matrix_id: "m".into(),
                row,
                column,
                at,
                rotation: 0.0,
                size: point(18.0, 18.0),
            }
        })
        .collect()
}

fn placements() -> Vec<KeycapPlacement> {
    placements_along(false)
}

fn overlap_placement(
    id: &str,
    matrix_id: &str,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    rotation: f64,
) -> KeycapPlacement {
    KeycapPlacement {
        id: id.into(),
        matrix_id: matrix_id.into(),
        row: 0,
        column: 0,
        at: point(x, y),
        rotation,
        size: point(width, height),
    }
}

/// One runner for the single-matrix plan shape every reflow test shares.
fn plan_for(
    document: &ProjectDoc,
    matrix: &Matrix,
    scene: &MatrixScene,
    placements: &[KeycapPlacement],
    selected: &BTreeSet<String>,
    units: Vec2,
    axis: Option<ResizeAxis>,
) -> KeycapResizePlan {
    plan_resize(KeycapResizeInput {
        document,
        matrices: std::slice::from_ref(matrix),
        scenes: std::slice::from_ref(scene),
        placements,
        selected_ids: selected,
        units,
        axis,
    })
    .expect("a supported accepted selection should make one plan")
}

/// Ticket 33: the planner exposes the same resize as typed-edit payloads, and
/// the payloads match the planned document exactly.
fn assert_typed_plan_matches_document(plan: &KeycapResizePlan, document: &ProjectDoc) {
    // Absolute poses match the planned document exactly, in sorted id order.
    let expected_moves: Vec<(String, Vec2)> = plan
        .document
        .parts
        .iter()
        .filter(|part| {
            document
                .parts
                .iter()
                .find(|before| before.id == part.id)
                .is_some_and(|before| before.pose.at != part.pose.at)
        })
        .map(|part| (part.id.clone(), part.pose.at))
        .collect();
    assert_eq!(
        plan.moves
            .iter()
            .map(|position| (position.id.clone(), position.at))
            .collect::<Vec<_>>(),
        expected_moves
    );
    // Every changed cell offset matches the planned matrix exactly.
    let planned: Vec<_> = plan
        .document
        .matrices
        .iter()
        .find(|matrix| matrix.id == "m")
        .unwrap()
        .cells
        .iter()
        .filter(|cell| cell.offset.is_some())
        .map(|cell| (cell.row, cell.column, cell.offset.unwrap()))
        .collect();
    assert_eq!(
        plan.offsets
            .iter()
            .map(|offset| (offset.row, offset.column, offset.offset.unwrap()))
            .collect::<Vec<_>>(),
        planned
    );
    assert!(plan.offsets.iter().all(|offset| offset.matrix_id == "m"));
}

/// One overlap scenario: input envelopes and the pairs that must overlap,
/// in stable order.
type OverlapCase = (Vec<KeycapPlacement>, Vec<(String, String)>);

#[test]
fn overlap_queries_use_oriented_rectangles_and_stable_equal_min_x_order() {
    let cases: Vec<OverlapCase> = vec![
        // Edge contact is not an overlap, but a 0.001 mm crossing is — even
        // across matrices.
        (
            vec![
                overlap_placement("a", "m1", 0.0, 0.0, 18.0, 18.0, 0.0),
                overlap_placement("b", "m2", 18.0, 0.0, 18.0, 18.0, 0.0),
            ],
            vec![],
        ),
        (
            vec![
                overlap_placement("a", "m1", 0.0, 0.0, 18.0, 18.0, 0.0),
                overlap_placement("b", "m2", 17.999, 0.0, 18.0, 18.0, 0.0),
            ],
            vec![("a".into(), "b".into())],
        ),
        // These thin rotated envelopes have overlapping axis-aligned bounds, but
        // their oriented rectangles are separated along the short axis.
        (
            vec![
                overlap_placement("upper", "m1", 0.0, 0.0, 18.0, 4.0, 45.0),
                overlap_placement("lower", "m2", -5.656854, 5.656854, 18.0, 4.0, 45.0),
            ],
            vec![],
        ),
        // Equal minimum-X bounds keep accepted document-parts order.
        (
            vec![
                overlap_placement("first", "m2", 0.0, 0.0, 18.0, 4.0, 45.0),
                overlap_placement("second", "m1", 0.0, 0.0, 18.0, 4.0, 45.0),
                overlap_placement("third", "m3", 0.0, 0.0, 18.0, 4.0, 45.0),
            ],
            vec![
                ("first".into(), "second".into()),
                ("first".into(), "third".into()),
                ("second".into(), "third".into()),
            ],
        ),
    ];
    for (placements, expected) in cases {
        assert_eq!(overlapping_pairs(&placements), expected);
    }
}

#[test]
fn widening_selected_key_reflows_row_neighbors_and_preserves_group_center() {
    let matrix = matrix();
    let document = document(&matrix);
    let placements = placements();
    let plan = plan_for(
        &document,
        &matrix,
        &scene(),
        &placements,
        &BTreeSet::from(["b".into()]),
        point(2.0, 1.0),
        None,
    );

    assert_eq!(plan.document.parts[1].keycap, Some(point(37.0, 18.0)));
    assert!((plan.document.parts[0].pose.at.x + 9.5).abs() < 1e-8);
    assert!((plan.document.parts[2].pose.at.x - 47.5).abs() < 1e-8);
    let matrix = plan
        .document
        .matrices
        .iter()
        .find(|matrix| matrix.id == "m")
        .unwrap();
    let changed_cells: Vec<_> = matrix
        .cells
        .iter()
        .filter(|cell| cell.offset.is_some())
        .collect();
    assert_eq!(changed_cells.len(), 2);
    assert_eq!(plan.document.revision, 6);
    assert_eq!(plan.target_ids, vec!["a", "b", "c", "m"]);
    assert_typed_plan_matches_document(&plan, &document);
}

#[test]
fn axis_resize_preserves_other_axis_for_each_mixed_selected_key() {
    let matrix = matrix();
    let mut document = document(&matrix);
    document.parts[0].keycap = Some(point(18.0, 37.0));
    let mut placements = placements();
    placements[0].size = point(18.0, 37.0);
    let plan = plan_for(
        &document,
        &matrix,
        &scene(),
        &placements,
        &BTreeSet::from(["a".into(), "b".into()]),
        point(2.0, 4.0),
        Some(ResizeAxis::X),
    );
    assert_eq!(plan.document.parts[0].keycap, Some(point(37.0, 37.0)));
    assert_eq!(plan.document.parts[1].keycap, Some(point(37.0, 18.0)));
}

#[test]
fn invalid_units_and_unchanged_selection_create_no_plan() {
    let matrix = matrix();
    let document = document(&matrix);
    let placements = placements();
    for (units, selected) in [
        (point(f64::NAN, 1.0), BTreeSet::from(["b".into()])),
        (point(1.0, 1.0), BTreeSet::from(["b".into()])),
    ] {
        assert!(
            plan_resize(KeycapResizeInput {
                document: &document,
                matrices: std::slice::from_ref(&matrix),
                scenes: &[scene()],
                placements: &placements,
                selected_ids: &selected,
                units,
                axis: None,
            })
            .is_none()
        );
    }
}

/// The single-column document, scene, and placements every vertical reflow
/// test shares. `assemblies` adds diode/LED membership plus companion parts
/// so the assembly-following variant needs no extra setup.
fn tall_column_matrix(assemblies: bool) -> Matrix {
    let mut matrix = matrix();
    matrix.rows = 3;
    matrix.columns = 1;
    matrix.part_ids = vec!["a".into(), "b".into(), "c".into()];
    matrix.cells = (0..3)
        .map(|row| MatrixCell {
            shift: None,
            bend: None,
            deleted: false,
            row,
            column: 0,
            enabled: true,
            definition_id: None,
            variant: None,
            offset: None,
            rotation: None,
            assemblies: if assemblies {
                assembly_parts(false)
            } else {
                Vec::new()
            },
            assemblies_local: None,
        })
        .collect();
    matrix
}

fn tall_column_document(matrix: &Matrix, companions: bool) -> ProjectDoc {
    let mut document = document(matrix);
    for (index, part) in document.parts.iter_mut().enumerate() {
        part.pose.at = point(0.0, index as f64 * 19.0);
    }
    if companions {
        for (index, id) in ["a", "b", "c"].into_iter().enumerate() {
            for suffix in ["diode", "led"] {
                let mut companion = part(&format!("{id}/{suffix}"), 3.0);
                companion.pose.at.y = index as f64 * 19.0 + 4.0;
                companion.keycap = None;
                document.parts.push(companion);
            }
        }
        document.boards[0].part_ids = document.parts.iter().map(|part| part.id.clone()).collect();
    } else {
        document.boards[0].part_ids = matrix.part_ids.clone();
    }
    document
}

fn tall_column_scene() -> MatrixScene {
    MatrixScene {
        matrix_id: "m".into(),
        cells: (0..3)
            .map(|row| {
                scene_cell(
                    row,
                    0,
                    ["a", "b", "c"][row as usize],
                    point(0.0, row as f64 * 19.0),
                )
            })
            .collect(),
        columns: vec![column_basis(0)],
        companions: vec![],
    }
}

fn tall_column_placements() -> Vec<KeycapPlacement> {
    placements_along(true)
}

#[test]
fn tall_resize_reflows_same_column_on_projected_y_axis() {
    let matrix = tall_column_matrix(false);
    let document = tall_column_document(&matrix, false);
    let plan = plan_for(
        &document,
        &matrix,
        &tall_column_scene(),
        &tall_column_placements(),
        &BTreeSet::from(["b".into()]),
        point(1.0, 2.0),
        None,
    );
    assert_eq!(plan.document.parts[1].keycap, Some(point(18.0, 37.0)));
    assert!((plan.document.parts[0].pose.at.y + 9.5).abs() < 1e-8);
    assert!((plan.document.parts[2].pose.at.y - 47.5).abs() < 1e-8);
}

#[test]
fn tall_resize_moves_neighbor_assembly_parts_with_their_switch() {
    let matrix = tall_column_matrix(true);
    let document = tall_column_document(&matrix, true);
    let plan = plan_for(
        &document,
        &matrix,
        &tall_column_scene(),
        &tall_column_placements(),
        &BTreeSet::from(["b".into()]),
        point(1.0, 2.0),
        None,
    );
    for id in ["a", "b", "c"] {
        let host = plan
            .document
            .parts
            .iter()
            .find(|part| part.id == id)
            .unwrap();
        for suffix in ["diode", "led"] {
            let companion = plan
                .document
                .parts
                .iter()
                .find(|part| part.id == format!("{id}/{suffix}"))
                .unwrap();
            assert!((companion.pose.at.x - host.pose.at.x - 3.0).abs() < 1e-8);
            assert!(
                (companion.pose.at.y - host.pose.at.y - 4.0).abs() < 1e-8,
                "{id}/{suffix} must follow its switch during key-size reflow"
            );
        }
    }
    assert_eq!(plan.document.parts[1].keycap, Some(point(18.0, 37.0)));
    assert!((plan.document.parts[0].pose.at.y + 9.5).abs() < 1e-8);
    assert!((plan.document.parts[2].pose.at.y - 47.5).abs() < 1e-8);
}

/// The rotated single-column matrix the accepted-history seam replays, with
/// and without a mirror.
fn assembly_history_matrix(mirror: Option<Mirror>) -> Matrix {
    let mut matrix = tall_column_matrix(false);
    matrix.rotation = Some(23.0);
    matrix.mirror = mirror;
    matrix.part_ids.clear();
    for cell in &mut matrix.cells {
        cell.assemblies = assembly_parts(true);
    }
    matrix
}

#[test]
fn accepted_rotated_and_mirrored_resize_preserves_assemblies_through_history() {
    let unpack = |result: Result<boardstudio_core::CommittedScene, String>| {
        let committed = result.expect("Core accepts the fixture edit");
        (committed.document, committed.scene)
    };
    for mirror in [None, Some(Mirror::X)] {
        let mut engine = boardstudio_core::CoreEngine::new();
        let mut initial = ProjectDoc::empty("project", "Assembly resize");
        initial.boards = document(&matrix()).boards;
        initial.boards[0].part_ids.clear();
        initial.definitions.push(
            serde_json::from_value(serde_json::json!({
                "id": "switch", "name": "Switch", "kind": "switch",
                "courtyard": [{"x": -3.0, "y": -3.0}, {"x": 3.0, "y": -3.0}, {"x": 3.0, "y": 3.0}],
                "pads": []
            }))
            .unwrap(),
        );
        engine.open(initial).expect("Core opens the fixture");
        let matrix = assembly_history_matrix(mirror);
        let (accepted, scene) = unpack(engine.commit_edit(EditCommand {
            base_revision: 0,
            transaction_id: "create".into(),
            phase: EditPhase::Commit,
            target_ids: vec![matrix.id.clone()],
            operation: EditOperation::SetMatrix {
                matrix,
                definitions: None,
            },
        }));
        let placements: Vec<_> = scene.matrix_scenes[0]
            .cells
            .iter()
            .map(|cell| KeycapPlacement {
                id: cell.member_id.clone().unwrap(),
                matrix_id: "m".into(),
                row: cell.row,
                column: cell.column,
                at: cell.pose.at,
                rotation: cell.pose.rotation,
                size: point(18.0, 18.0),
            })
            .collect();
        let selected = BTreeSet::from([placements[1].id.clone()]);
        let plan = plan_resize(KeycapResizeInput {
            document: &accepted,
            matrices: &accepted.matrices,
            scenes: &scene.matrix_scenes,
            placements: &placements,
            selected_ids: &selected,
            units: point(1.0, 2.0),
            axis: Some(ResizeAxis::Y),
        })
        .unwrap();
        let (saved, saved_scene) = unpack(engine.commit_edit(EditCommand {
            base_revision: accepted.revision,
            transaction_id: "resize".into(),
            phase: EditPhase::Commit,
            // Ticket 33: the planner output commits as the typed edit.
            target_ids: plan.target_ids.clone(),
            operation: EditOperation::SetKeycapSize {
                sizes: plan.sizes.clone(),
                moves: plan.moves.clone(),
                offsets: plan.offsets.clone(),
            },
        }));
        for placement in &placements {
            let original_host = accepted
                .parts
                .iter()
                .find(|part| part.id == placement.id)
                .unwrap();
            let host = saved
                .parts
                .iter()
                .find(|part| part.id == placement.id)
                .unwrap();
            let projected = saved_scene.matrix_scenes[0]
                .cells
                .iter()
                .find(|cell| cell.row == placement.row)
                .unwrap();
            assert!((projected.pose.at.x - host.pose.at.x).abs() < 1e-8);
            assert!((projected.pose.at.y - host.pose.at.y).abs() < 1e-8);
            for suffix in ["diode", "led"] {
                let id = format!("{}/{suffix}", placement.id);
                let before = accepted.parts.iter().find(|part| part.id == id).unwrap();
                let after = saved.parts.iter().find(|part| part.id == id).unwrap();
                assert!(
                    (after.pose.at.x - host.pose.at.x - before.pose.at.x + original_host.pose.at.x)
                        .abs()
                        < 1e-8
                );
                assert!(
                    (after.pose.at.y - host.pose.at.y - before.pose.at.y + original_host.pose.at.y)
                        .abs()
                        < 1e-8,
                    "{id} must retain its assembly offset in the accepted document"
                );
                assert_eq!(after.pose.rotation, before.pose.rotation);
                assert_eq!(after.side, before.side);
            }
        }
        let (undone, _) = unpack(engine.undo());
        assert_eq!(undone.parts, accepted.parts);
        assert_eq!(undone.matrices, accepted.matrices);
        let (redone, _) = unpack(engine.redo());
        assert_eq!(redone.parts, saved.parts);
        assert_eq!(redone.matrices, saved.matrices);
    }
}

#[test]
fn same_board_pair_resize_writes_source_key_only_and_mirrors_through_history() {
    use boardstudio_model::mirrored_half::{MirrorDestination, MirroredPair, mirrored_part_id};

    let mut initial = ProjectDoc::empty("project", "Paired resize");
    initial.boards = document(&matrix()).boards;
    initial.boards[0].part_ids.clear();
    initial.definitions.push(
        serde_json::from_value(serde_json::json!({
            "id": "switch", "name": "Switch", "kind": "switch",
            "courtyard": [{"x": -3.0, "y": -3.0}, {"x": 3.0, "y": -3.0}, {"x": 3.0, "y": 3.0}],
            "pads": []
        }))
        .unwrap(),
    );
    let mut engine = boardstudio_core::CoreEngine::new();
    engine.open(initial).expect("open doc");
    let mut source_matrix = tall_column_matrix(false);
    source_matrix.rows = 1;
    source_matrix.columns = 1;
    source_matrix.cells.truncate(1);
    source_matrix.part_ids.clear();
    let created = engine
        .commit_edit(EditCommand {
            base_revision: 0,
            transaction_id: "create".into(),
            phase: EditPhase::Commit,
            target_ids: vec![source_matrix.id.clone()],
            operation: EditOperation::SetMatrix {
                matrix: source_matrix,
                definitions: None,
            },
        })
        .expect("create matrix");
    let mut paired = created.document;
    paired.layouts = vec![
        Layout {
            id: "left".into(),
            name: "Left".into(),
            board_id: "board".into(),
            matrix_ids: vec!["m".into()],
            part_ids: vec![],
            mirror_link: None,
        },
        Layout {
            id: "right".into(),
            name: "Right".into(),
            board_id: "board".into(),
            matrix_ids: vec![],
            part_ids: vec![],
            mirror_link: None,
        },
    ];
    paired.mirrored_pairs.push(MirroredPair {
        id: "pair-1".into(),
        source: MirrorDestination::SameBoardLayout("left".into()),
        destination: MirrorDestination::SameBoardLayout("right".into()),
        mapping: Pose2 {
            at: point(200.0, 0.0),
            rotation: 0.0,
        },
        overrides: vec![],
    });
    let opened = engine.open(paired).expect("reopen paired");
    let resolved = boardstudio_application::resolved_document(&opened.document);
    let source_key_id = opened.document.matrices[0].part_ids[0].clone();
    let partner_key_id = mirrored_part_id(
        &opened.document,
        &opened.document.mirrored_pairs[0],
        &source_key_id,
    );

    // Selecting either the authored source key or the resolved partner key must
    // yield an edit targeting only the authored source key so CoreEngine admits it.
    let resolved_placements =
        crate::keycap_size_logic::placements(&resolved, &opened.scene.matrix_scenes, "board");
    assert!(resolved_placements.iter().any(|p| p.id == partner_key_id));
    let accepted_placements = crate::keycap_size_logic::placements(
        &opened.document,
        &opened.scene.matrix_scenes,
        "board",
    );
    for (docs_matrices, place_list, selected_id) in [
        (&opened.document, &accepted_placements, &source_key_id),
        (&resolved, &resolved_placements, &partner_key_id),
    ] {
        let plan = plan_resize(KeycapResizeInput {
            document: docs_matrices,
            matrices: &docs_matrices.matrices,
            scenes: &opened.scene.matrix_scenes,
            placements: place_list,
            selected_ids: &BTreeSet::from([selected_id.clone()]),
            units: point(2.0, 1.0),
            axis: Some(ResizeAxis::X),
        })
        .expect("resize plan");
        assert_eq!(plan.sizes.keys().collect::<Vec<_>>(), vec![&source_key_id]);
        assert!(
            !plan.target_ids.iter().any(|id| id == &partner_key_id),
            "edit must never target derived partner {partner_key_id}"
        );
    }

    let plan = plan_resize(KeycapResizeInput {
        document: &opened.document,
        matrices: &opened.document.matrices,
        scenes: &opened.scene.matrix_scenes,
        placements: &accepted_placements,
        selected_ids: &BTreeSet::from([source_key_id.clone()]),
        units: point(2.0, 1.0),
        axis: Some(ResizeAxis::X),
    })
    .unwrap();
    let saved = engine
        .commit_edit(EditCommand {
            base_revision: opened.document.revision,
            transaction_id: "resize-paired".into(),
            phase: EditPhase::Commit,
            target_ids: plan.target_ids,
            operation: EditOperation::SetKeycapSize {
                sizes: plan.sizes,
                moves: plan.moves,
                offsets: plan.offsets,
            },
        })
        .expect("Core admits source-only paired keycap resize");

    let resolved_saved = boardstudio_application::resolved_document(&saved.document);
    let source_part = resolved_saved
        .parts
        .iter()
        .find(|p| p.id == source_key_id)
        .unwrap();
    let partner_part = resolved_saved
        .parts
        .iter()
        .find(|p| p.id == partner_key_id)
        .unwrap();
    assert_eq!(source_part.keycap, Some(point(37.0, 18.0)));
    assert_eq!(partner_part.keycap, Some(point(37.0, 18.0)));

    let undone = engine.undo().expect("undo");
    let resolved_undone = boardstudio_application::resolved_document(&undone.document);
    assert_eq!(
        resolved_undone
            .parts
            .iter()
            .find(|p| p.id == partner_key_id)
            .unwrap()
            .keycap,
        None
    );
    let redone = engine.redo().expect("redo");
    assert_eq!(redone.document.parts, saved.document.parts);

    // Exercise derived-key selection directly through the real resolver (`resize_resolver_for`).
    use boardstudio_application::{AcceptedSnapshot, Resolution, SessionEpoch, SnapshotToken};
    use std::sync::Arc;

    let before_resolver = engine.undo().expect("undo back to baseline paired size");
    let accepted_snap = AcceptedSnapshot {
        token: SnapshotToken(2),
        session_epoch: SessionEpoch(1),
        document: Arc::new(before_resolver.document.clone()),
        scene: Arc::new(before_resolver.scene.clone()),
    };
    let resolved_selected = crate::keycap_size_logic::resolved_selected_keycap_ids(
        &accepted_snap.document,
        std::slice::from_ref(&partner_key_id),
        &crate::keycap_size_logic::placements(
            &accepted_snap.document,
            &accepted_snap.scene.matrix_scenes,
            "board",
        ),
    );
    assert_eq!(resolved_selected, BTreeSet::from([source_key_id.clone()]));
    let Resolution::Submit(edit) = crate::keycap_size_logic::resize_resolver_for(
        &before_resolver.document,
        "board".into(),
        vec![partner_key_id.clone()],
        point(2.25, 1.0),
        Some(ResizeAxis::X),
    )
    .resolve(&accepted_snap) else {
        panic!("expected derived partner selection to submit resize on authored source");
    };
    let via_partner = engine
        .commit_edit(EditCommand {
            base_revision: before_resolver.document.revision,
            transaction_id: "resize-via-partner".into(),
            phase: EditPhase::Commit,
            target_ids: edit.target_ids,
            operation: edit.operation,
        })
        .expect("Core accepts resolver edit triggered by partner key selection");
    let resolved_via_partner = boardstudio_application::resolved_document(&via_partner.document);
    assert_eq!(
        resolved_via_partner
            .parts
            .iter()
            .find(|p| p.id == partner_key_id)
            .unwrap()
            .keycap,
        Some(point(41.75, 18.0))
    );

    // Local derived key must NOT map to or resize the authored source key.
    let local_doc = engine
        .commit_edit(EditCommand {
            base_revision: via_partner.document.revision,
            transaction_id: "make-local".into(),
            phase: EditPhase::Commit,
            target_ids: vec![partner_key_id.clone()],
            operation: EditOperation::SetHalfException {
                pair_id: "pair-1".into(),
                kind: boardstudio_model::model::MirroredItemKind::Part,
                mirror_id: partner_key_id.clone(),
                state: boardstudio_model::model::HalfExceptionState::Local,
            },
        })
        .expect("make partner key local");
    assert_eq!(
        crate::keycap_size_logic::authored_keycap_id(&local_doc.document, &partner_key_id),
        None
    );
    let local_snap = AcceptedSnapshot {
        token: SnapshotToken(3),
        session_epoch: SessionEpoch(1),
        document: Arc::new(local_doc.document.clone()),
        scene: Arc::new(local_doc.scene.clone()),
    };
    assert!(matches!(
        crate::keycap_size_logic::resize_resolver_for(
            &local_doc.document,
            "board".into(),
            vec![partner_key_id],
            point(1.5, 1.0),
            Some(ResizeAxis::X),
        )
        .resolve(&local_snap),
        Resolution::Retire(_)
    ));
}
