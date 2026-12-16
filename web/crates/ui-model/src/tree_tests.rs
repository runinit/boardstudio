use super::{
    AcceptedSource, Grouping, TreeContext, TreeItem, TreeKind, build_tree, part_context,
    retained_coordinates,
};
use crate::state::TreeCellAnchor;
use boardstudio_application::{AcceptedSnapshot, ReadModel, SessionEpoch, SnapshotToken};
use boardstudio_model::model::{BoardOutlineScene, OutlineBridge, ProjectDoc, SceneDelta};
use boardstudio_web_runtime::test_support::empty_scene;
use std::{collections::BTreeSet, sync::Arc};

fn grouped_part_tree(model: &ReadModel, expanded: &BTreeSet<String>) -> Vec<TreeItem> {
    let Some(snapshot) = &model.accepted else {
        return vec![];
    };
    super::grouped_part_tree(
        &boardstudio_application::resolved_document(&snapshot.document),
        &model.active_board_id,
        expanded,
        &snapshot.scene,
    )
}

fn expanded_set(ids: &[&str]) -> BTreeSet<String> {
    ids.iter().map(|id| (*id).to_owned()).collect()
}

fn document_mut(model: &mut ReadModel) -> &mut ProjectDoc {
    Arc::make_mut(&mut model.accepted.as_mut().unwrap().document)
}

fn scene_mut(model: &mut ReadModel) -> &mut SceneDelta {
    Arc::make_mut(&mut model.accepted.as_mut().unwrap().scene)
}

fn synthetic_outline_document() -> ProjectDoc {
    serde_json::from_str(include_str!(
        "../../../../core/tests/fixtures/synthetic-outline.json"
    ))
    .expect("synthetic outline fixture should deserialize")
}

fn accepted_model(document: ProjectDoc, board_id: &str) -> ReadModel {
    ReadModel {
        accepted: Some(AcceptedSnapshot {
            token: SnapshotToken(1),
            session_epoch: SessionEpoch(1),
            scene: empty_scene(document.revision),
            document: Arc::new(document),
        }),
        active_board_id: board_id.into(),
        ..ReadModel::default()
    }
}

fn standalone_component(part_id: &str) -> TreeContext {
    TreeContext::Component {
        part_id: Some(part_id.into()),
        matrix_id: None,
        row: None,
        column: None,
        assembly_id: None,
    }
}

fn bridge_scene(board_id: &str, matrix_id: &str, bridge_id: &str) -> BoardOutlineScene {
    BoardOutlineScene {
        case_outline: None,
        board_id: board_id.into(),
        source_contours: Vec::new(),
        bridges: vec![OutlineBridge {
            id: bridge_id.into(),
            width: 10.0,
            points: Vec::new(),
            part_ids: Vec::new(),
            matrix_ids: vec![matrix_id.into()],
            authored: false,
        }],
        gaps: Vec::new(),
    }
}

#[test]
fn stored_row_grouping_and_empty_model_projection_remain_defined() {
    let document = synthetic_outline_document();
    let mut expanded = super::default_disclosures(&document, "main");
    expanded.extend(expanded_set(&[
        "half-group:main:Left half",
        "half-group:main:Right half",
        "half:matrix-layout",
    ]));
    let row_grouped = build_tree(
        &document,
        "main",
        Grouping::from_storage(Some("row".into())),
        &expanded,
        &[],
        &[],
    );
    assert!(row_grouped.iter().any(|item| item.kind == TreeKind::Row));

    let empty = ReadModel::default();
    let matrix = TreeContext::Matrix {
        matrix_id: "matrix".into(),
    };
    assert_eq!(super::resolve_selection(&empty, &matrix), None);
    assert_eq!(super::context_for_part(&empty, "missing-part"), None);
    assert_eq!(
        super::SelectionSource::new(&empty).and_then(|s| s.cell("matrix", 0, 0)),
        None
    );
}

fn part_context_model() -> ReadModel {
    use serde_json::json;

    let mut document = synthetic_outline_document();
    let ids = [
        "key-1",
        "key-10",
        "key-10/diode/path",
        "key-10/unknown",
        "disabled",
        "disabled/diode",
        "standalone",
        "off-board",
    ];
    let part = document.parts[0].clone();
    document.parts = ids
        .iter()
        .map(|id| {
            let mut part = part.clone();
            part.id = (*id).into();
            part
        })
        .collect();
    document.boards[0].part_ids = ids[..7].iter().map(|id| (*id).into()).collect();
    document.boards[0].part_ids.push("missing".into());
    document.matrices = vec![serde_json::from_value(json!({
        "id": "matrix", "rows": 1, "columns": 3,
        "pitch": {"x": 19, "y": 19}, "origin": {"x": 0, "y": 0},
        "definitionId": "switch", "partIds": &ids[..6], "boardId": "main",
        "cells": [
            {"row": 0, "column": 0, "enabled": true, "assemblies": [{"id": "diode", "definitionId": "diode", "offset": {"x": 0, "y": 0}}]},
            {"row": 0, "column": 1, "enabled": true, "assemblies": [{"id": "diode/path", "definitionId": "diode", "offset": {"x": 0, "y": 0}}]},
            {"row": 0, "column": 2, "enabled": false, "assemblies": [{"id": "diode", "definitionId": "diode", "offset": {"x": 0, "y": 0}}]}
        ]
    })).unwrap()];
    let scene = serde_json::from_value(json!({
        "revision": 0, "transactionId": "context-test", "changedIds": [],
        "transforms": [], "matrixScenes": [{
            "matrixId": "matrix", "columns": [], "cells": [
                {"row": 0, "column": 0, "enabled": true, "memberId": "key-1", "pose": {"at": {"x": 0, "y": 0}, "rotation": 0}, "shiftFrame": {"origin": {"x": 0, "y": 0}, "rotation": 0, "axisX": {"x": 1, "y": 0}, "axisY": {"x": 0, "y": 1}}, "offsetFrame": {"origin": {"x": 0, "y": 0}, "rotation": 0, "axisX": {"x": 1, "y": 0}, "axisY": {"x": 0, "y": 1}}},
                {"row": 0, "column": 1, "enabled": true, "memberId": "key-10", "pose": {"at": {"x": 19, "y": 0}, "rotation": 0}, "shiftFrame": {"origin": {"x": 19, "y": 0}, "rotation": 0, "axisX": {"x": 1, "y": 0}, "axisY": {"x": 0, "y": 1}}, "offsetFrame": {"origin": {"x": 19, "y": 0}, "rotation": 0, "axisX": {"x": 1, "y": 0}, "axisY": {"x": 0, "y": 1}}},
                {"row": 0, "column": 2, "enabled": false, "memberId": "disabled", "pose": {"at": {"x": 38, "y": 0}, "rotation": 0}, "shiftFrame": {"origin": {"x": 38, "y": 0}, "rotation": 0, "axisX": {"x": 1, "y": 0}, "axisY": {"x": 0, "y": 1}}, "offsetFrame": {"origin": {"x": 38, "y": 0}, "rotation": 0, "axisX": {"x": 1, "y": 0}, "axisY": {"x": 0, "y": 1}}}
            ]
        }], "contours": [], "boardContours": [], "boardReadiness": [], "findings": [],
        "readiness": {"layout": true, "outline": false, "pcb": false, "case": false}
    })).unwrap();
    ReadModel {
        accepted: Some(AcceptedSnapshot {
            token: SnapshotToken(1),
            session_epoch: SessionEpoch(1),
            document: Arc::new(document),
            scene: Arc::new(scene),
        }),
        active_board_id: "main".into(),
        ..ReadModel::default()
    }
}

#[test]
fn part_context_preserves_exact_primary_and_assembly_membership() {
    let model = part_context_model();
    assert_eq!(
        super::context_for_part(&model, "key-10"),
        Some(TreeContext::Key {
            matrix_id: "matrix".into(),
            row: 0,
            column: 1,
        })
    );
    assert_eq!(
        super::context_for_part(&model, "key-10/diode/path"),
        Some(TreeContext::Component {
            part_id: Some("key-10/diode/path".into()),
            matrix_id: Some("matrix".into()),
            row: Some(0),
            column: Some(1),
            assembly_id: Some("diode/path".into()),
        })
    );
    for id in [
        "key-10/unknown",
        "disabled",
        "disabled/diode",
        "off-board",
        "missing",
    ] {
        assert_eq!(super::context_for_part(&model, id), None, "{id}");
    }
    assert_eq!(
        super::context_for_part(&model, "standalone"),
        Some(TreeContext::Component {
            part_id: Some("standalone".into()),
            matrix_id: None,
            row: None,
            column: None,
            assembly_id: None,
        })
    );
    for (id, expected) in [
        ("standalone", Some(vec!["standalone".to_owned()])),
        ("off-board", Some(vec![])),
        ("missing", None),
    ] {
        let context = TreeContext::Component {
            part_id: Some(id.into()),
            matrix_id: None,
            row: None,
            column: None,
            assembly_id: None,
        };
        assert_eq!(super::resolve_selection(&model, &context), expected, "{id}");
    }
    assert_eq!(
        super::resolve_selection(
            &model,
            &TreeContext::Key {
                matrix_id: "matrix".into(),
                row: 0,
                column: 2
            }
        ),
        Some(vec![]),
        "a disabled primary stays an empty selection"
    );
    assert_eq!(
        super::resolve_selection(
            &model,
            &TreeContext::Matrix {
                matrix_id: "matrix".into()
            }
        ),
        Some(vec![
            "key-1".into(),
            "key-10".into(),
            "key-10/diode/path".into()
        ]),
        "bulk selection preserves enabled primary and declared companion order"
    );
}

#[test]
fn bulk_eligibility_preserves_context_rules_without_per_part_lookups() {
    for variant in 0..6 {
        let mut model = part_context_model();
        match variant {
            1 => document_mut(&mut model).matrices[0].board_id = None,
            2 => document_mut(&mut model).matrices[0].board_id = Some("other-board".into()),
            3 => scene_mut(&mut model).matrix_scenes.clear(),
            4 => {
                let document = document_mut(&mut model);
                document.boards[0].part_ids.reverse();
                document.boards[0].part_ids.push("key-10".into());
                document.parts.retain(|part| part.id != "key-10");
            }
            5 => document_mut(&mut model).boards[0]
                .part_ids
                .push("key-1".into()),
            _ => {}
        }
        let ids = document_mut(&mut model).boards[0].part_ids.clone();
        let expected: Vec<_> = ids
            .iter()
            .filter(|id| super::context_for_part(&model, id).is_some())
            .cloned()
            .collect();
        super::CONTEXT_LOOKUPS.set(0);
        let projected = crate::selection::SelectionMembership::project(&model);
        assert_eq!(projected.eligible, expected, "cached variant {variant}");
        let parts = &model.accepted.as_ref().unwrap().document.parts;
        assert_eq!(
            projected.live,
            ids.into_iter()
                .filter(|id| parts.iter().any(|p| p.id == *id))
                .collect::<Vec<_>>()
        );
        assert_eq!(
            crate::selection::eligible_live_ids(&model),
            expected,
            "variant {variant}"
        );
        assert_eq!(
            super::CONTEXT_LOOKUPS.get(),
            0,
            "bulk lookup must not resolve every part separately"
        );
    }
}

#[test]
fn column_selection_visits_cell_configuration_once() {
    let mut model = part_context_model();
    let matrix = &mut document_mut(&mut model).matrices[0];
    let template = matrix.cells[0].clone();
    matrix.cells = (0..64)
        .map(|column| {
            let mut cell = template.clone();
            cell.column = column;
            cell.enabled = true;
            cell
        })
        .collect();
    matrix.columns = 64;
    let scene = &mut scene_mut(&mut model).matrix_scenes[0];
    let template = scene.cells[0].clone();
    scene.cells = (0..64)
        .map(|column| {
            let mut cell = template.clone();
            cell.column = column;
            cell.enabled = true;
            cell
        })
        .collect();
    super::CELL_CONFIG_VISITS.set(0);
    let column = |column| TreeContext::Column {
        matrix_id: "matrix".into(),
        column,
    };
    assert_eq!(
        super::resolve_selection(&model, &column(63)),
        Some(vec!["key-1".into()])
    );
    assert!(
        super::CELL_CONFIG_VISITS.get() <= 64,
        "column lookup repeatedly scans configuration: {} visits",
        super::CELL_CONFIG_VISITS.get()
    );
    // The fixture projects the same primary in all columns. The last one wins.
    assert_eq!(super::resolve_selection(&model, &column(0)), Some(vec![]));
}

#[test]
fn matrix_context_validation_skips_member_projection_and_preserves_empty_contexts() {
    for variant in 0..6 {
        let mut model = part_context_model();
        match variant {
            1 => document_mut(&mut model).matrices[0].board_id = None,
            2 => document_mut(&mut model).matrices[0].board_id = Some("other-board".into()),
            3 => scene_mut(&mut model).matrix_scenes.clear(),
            4 => model.active_board_id = "missing-board".into(),
            5 => model.accepted = None,
            _ => {}
        }
        for context in [
            TreeContext::Matrix {
                matrix_id: "matrix".into(),
            },
            TreeContext::Row {
                matrix_id: "matrix".into(),
                row: 0,
            },
            TreeContext::Row {
                matrix_id: "matrix".into(),
                row: 1,
            },
            TreeContext::Column {
                matrix_id: "matrix".into(),
                column: 2,
            },
            TreeContext::Column {
                matrix_id: "matrix".into(),
                column: 3,
            },
            TreeContext::Key {
                matrix_id: "matrix".into(),
                row: 0,
                column: 2,
            },
            TreeContext::Matrix {
                matrix_id: "missing".into(),
            },
        ] {
            let expected = super::resolve_selection(&model, &context).is_some();
            super::CELL_CONFIG_VISITS.set(0);
            let source = super::SelectionSource::new(&model);
            assert_eq!(
                source.as_ref().is_some_and(|s| s.is_resolvable(&context)),
                expected,
                "{context:?}"
            );
            // Every in-bounds cell is present in this fixture, including disabled column 2.
            let toolbar_cell = source.and_then(|s| s.selection_cell(&context, None));
            assert_eq!(toolbar_cell.is_some(), expected, "{context:?}");
            assert_eq!(
                super::CELL_CONFIG_VISITS.get(),
                0,
                "validity checks must not project matrix members"
            );
        }
    }
}

#[test]
fn deleted_cells_are_absent_from_tree_but_disabled_slots_remain() {
    let mut document = synthetic_outline_document();
    document.layouts.clear();
    document.matrices = vec![
        serde_json::from_value(serde_json::json!({
            "id": "matrix", "rows": 1, "columns": 2,
            "pitch": {"x": 19, "y": 19}, "origin": {"x": 0, "y": 0},
            "definitionId": "switch", "partIds": [], "boardId": "main",
            "cells": [
                {"row": 0, "column": 0, "enabled": false, "deleted": true},
                {"row": 0, "column": 1, "enabled": false}
            ]
        }))
        .unwrap(),
    ];
    for grouping in [Grouping::Row, Grouping::Column] {
        let expanded = expanded_set(&[
            "board:main",
            "layout:main",
            "matrix:matrix",
            "row:matrix:0",
            "column:matrix:0",
            "column:matrix:1",
        ]);
        let items = build_tree(&document, "main", grouping, &expanded, &[], &[]);
        assert!(
            !items.iter().any(|item| item.id == "key:matrix:0:0"),
            "a deleted key must not remain selectable as an empty slot"
        );
        assert!(
            items.iter().any(|item| item.id == "key:matrix:0:1"),
            "a disabled key keeps its empty slot for later enabling"
        );
    }
}

#[test]
fn explicit_finding_part_route_uses_component_context_without_changing_key_hit_context() {
    let ordinary_key = TreeContext::Key {
        matrix_id: "synthetic-matrix".into(),
        row: 0,
        column: 0,
    };
    assert_eq!(
        super::component_context_for_explicit_part("synthetic-switch-1", &ordinary_key),
        Some(TreeContext::Component {
            part_id: Some("synthetic-switch-1".into()),
            matrix_id: None,
            row: None,
            column: None,
            assembly_id: None,
        }),
        "an explicit Part finding action enters the component Inspector for that part"
    );
    assert_eq!(
        ordinary_key,
        TreeContext::Key {
            matrix_id: "synthetic-matrix".into(),
            row: 0,
            column: 0,
        },
        "the projection leaves ordinary canvas Key context intact"
    );
    assert_eq!(
        super::component_context_for_explicit_part(
            "synthetic-switch-1",
            &TreeContext::Board {
                board_id: "left".into(),
            },
        ),
        None,
        "non-part contexts cannot be converted into component selection"
    );
}

#[test]
fn bridge_has_same_board_selection_at_outline_and_owning_matrix_occurrences() {
    let document = synthetic_outline_document();
    let matrix_id = "matrix";
    let layout = document
        .layouts
        .iter()
        .find(|layout| layout.matrix_ids.iter().any(|id| id == matrix_id))
        .expect("synthetic fixture has a matrix layout");
    let bridge_id = "bridge-synthetic-matrix";
    let mut scene = bridge_scene("main", matrix_id, bridge_id);
    let mut standalone_bridge = scene.bridges[0].clone();
    standalone_bridge.id = "standalone-bridge".into();
    standalone_bridge.matrix_ids.clear();
    scene.bridges.push(standalone_bridge);
    let mut expanded = expanded_set(&["board:main", "outline:main"]);
    expanded.insert(format!("half:{}", layout.id));
    let items = build_tree(
        &document,
        "main",
        Grouping::Column,
        &expanded,
        &[],
        std::slice::from_ref(&scene),
    );

    let expected_context = TreeContext::Bridge {
        board_id: "main".into(),
        bridge_id: bridge_id.into(),
    };
    let occurrences: Vec<_> = items
        .iter()
        .filter(|item| {
            item.kind == TreeKind::Bridge && item.context.as_ref() == Some(&expected_context)
        })
        .collect();
    assert_eq!(
        occurrences.len(),
        2,
        "the Outline and owning layout/matrix routes should expose separate rows for one bridge"
    );
    assert_ne!(occurrences[0].id, occurrences[1].id);
    assert!(
        occurrences
            .iter()
            .all(|item| item.context.as_ref() == Some(&expected_context))
    );

    let matrix_occurrence = occurrences
        .iter()
        .find(|item| item.id == format!("half:{}:bridge:{bridge_id}", layout.id))
        .expect("owning matrix route keeps a distinct occurrence key");
    let layout_row = items
        .iter()
        .position(|item| item.id == format!("half:{}", layout.id))
        .expect("owning layout appears in the board tree");
    assert_eq!(matrix_occurrence.level, items[layout_row].level + 1);

    let standalone_context = TreeContext::Bridge {
        board_id: "main".into(),
        bridge_id: "standalone-bridge".into(),
    };
    let standalone: Vec<_> = items
        .iter()
        .filter(|row| row.context.as_ref() == Some(&standalone_context))
        .collect();
    assert_eq!(
        standalone.len(),
        1,
        "a board-only bridge has no layout occurrence"
    );
    assert!(standalone[0].id.starts_with("outline:main:"));

    expanded.remove("outline:main");
    let items_with_outline_closed = build_tree(
        &document,
        "main",
        Grouping::Column,
        &expanded,
        &[],
        &[scene],
    );
    assert!(items_with_outline_closed.iter().any(|item| {
        item.id == format!("half:{}:bridge:{bridge_id}", layout.id)
            && item.context.as_ref() == Some(&expected_context)
    }));
}

#[test]
fn pcb_inventory_shows_board_members_as_component_leaves_and_bridge_width() {
    use boardstudio_model::model::Side;

    let mut model = part_context_model();
    document_mut(&mut model)
        .parts
        .iter_mut()
        .find(|part| part.id == "key-10")
        .unwrap()
        .side = Side::Back;
    scene_mut(&mut model)
        .board_outline_scenes
        .push(bridge_scene("main", "matrix", "bridge"));
    let rows = grouped_part_tree(
        &model,
        &expanded_set(&[
            "board:main",
            "outline:main",
            "layout:main",
            "matrix:matrix",
            "category:Switches",
        ]),
    );
    assert_eq!(
        component_ids(&rows),
        [
            "disabled",
            "disabled/diode",
            "key-1",
            "key-10",
            "key-10/diode/path",
            "key-10/unknown",
            "standalone"
        ],
        "PCB inventory includes actual components regardless of Layout cell state"
    );
    for (id, side) in [("key-1", "front"), ("key-10", "back")] {
        let row = rows
            .iter()
            .find(|row| row.primary_id.as_deref() == Some(id))
            .unwrap();
        assert_eq!(row.context, Some(standalone_component(id)));
        assert!(!row.expandable);
        assert!(row.detail.as_deref().unwrap().ends_with(side));
    }
    let bridge = rows
        .iter()
        .find(|row| row.kind == TreeKind::Bridge)
        .unwrap();
    assert_eq!(bridge.detail.as_deref(), Some("10 mm"));
    assert!(rows.iter().all(|row| !matches!(
        row.kind,
        TreeKind::Layout | TreeKind::Matrix | TreeKind::Key
    )));
}

#[test]
fn pcb_inventory_requires_an_accepted_board_and_respects_board_disclosure() {
    let mut model = accepted_model(synthetic_outline_document(), "main");
    let rows = grouped_part_tree(&model, &BTreeSet::new());
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (rows[0].kind, rows[0].expanded),
        (TreeKind::Board, Some(false))
    );
    model.active_board_id = "missing".into();
    assert!(grouped_part_tree(&model, &expanded_set(&["board:missing"])).is_empty());
    model.accepted = None;
    assert!(grouped_part_tree(&model, &expanded_set(&["board:main"])).is_empty());
}

#[test]
fn outline_disclosure_exposes_generated_and_saved_version_contexts() {
    use boardstudio_model::model::{
        BoardOutline, OutlineProvenance, OutlineSnapshot, OutlineVersion,
    };

    let mut document = synthetic_outline_document();
    document.board_outlines.push(BoardOutline {
        board_id: "main".into(),
        active_version_id: Some("live".into()),
        versions: [("live", "My revision"), ("draft", "Another revision")]
            .map(|(id, name)| OutlineVersion {
                id: id.into(),
                name: name.into(),
                source: OutlineProvenance {
                    revision: 0,
                    version_id: None,
                },
                geometry: OutlineSnapshot {
                    features: vec![],
                    settings: Default::default(),
                    expected_regions: 1,
                    bridges: vec![],
                    protected_gaps: vec![],
                },
                ownership: Default::default(),
            })
            .into(),
        generated_last_valid: None,
        retired_version_ids: vec![],
    });
    for (expanded, is_open) in [
        (expanded_set(&["board:main"]), false),
        (expanded_set(&["board:main", "outline:main"]), true),
    ] {
        let rows = build_tree(&document, "main", Grouping::Column, &expanded, &[], &[]);
        let outline = rows
            .iter()
            .find(|row| row.kind == TreeKind::Outline)
            .unwrap();
        assert_eq!(outline.detail.as_deref(), Some("My revision"));
        assert_eq!(outline.expanded, Some(is_open));
        let versions = rows
            .into_iter()
            .filter(|row| row.kind == TreeKind::OutlineVersion)
            .map(|row| row.context.unwrap())
            .collect::<Vec<_>>();
        let expected = [None, Some("live"), Some("draft")].map(|id| TreeContext::OutlineVersion {
            board_id: "main".into(),
            version_id: id.map(str::to_owned),
        });
        assert_eq!(
            versions.as_slice(),
            if is_open { expected.as_slice() } else { &[] }
        );
    }
}

#[test]
fn unowned_matrices_follow_scene_order_before_unprojected_matrices() {
    let mut model = part_context_model();
    let document = document_mut(&mut model);
    document.layouts.clear();
    let template = document.matrices[0].clone();
    for id in ["z-projected", "a-unprojected", "b-unprojected"] {
        let mut matrix = template.clone();
        matrix.id = id.into();
        matrix.part_ids.clear();
        document.matrices.push(matrix);
    }
    let scene = scene_mut(&mut model);
    let mut first = scene.matrix_scenes[0].clone();
    first.matrix_id = "z-projected".into();
    scene.matrix_scenes.insert(0, first);
    let accepted = model.accepted.as_ref().unwrap();
    let expanded = expanded_set(&["board:main", "layout:main"]);
    let rows = build_tree(
        &accepted.document,
        "main",
        Grouping::Column,
        &expanded,
        &accepted.scene.matrix_scenes,
        &[],
    );
    let matrix_ids: Vec<_> = rows
        .iter()
        .filter_map(|row| match row.context.as_ref() {
            Some(TreeContext::Matrix { matrix_id }) => Some(matrix_id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        matrix_ids,
        ["z-projected", "matrix", "a-unprojected", "b-unprojected"]
    );
    assert!(
        build_tree(
            &accepted.document,
            "missing",
            Grouping::Column,
            &expanded,
            &[],
            &[]
        )
        .is_empty()
    );
}

#[test]
fn layout_owned_components_do_not_leak_into_the_unowned_layout_section() {
    let mut document = synthetic_outline_document();
    let ids = ["main/SW1", "main/SW2", "main/U1", "main/RST"];
    document.layouts[0].part_ids.extend(ids.map(str::to_owned));
    let rows = build_tree(
        &document,
        "main",
        Grouping::Column,
        &expanded_set(&["board:main", "layout:main", "half:matrix-layout"]),
        &[],
        &[],
    );
    assert!(!rows.iter().any(|row| row.id == "layout:main"));
    let layout = rows
        .iter()
        .find(|row| row.id == "half:matrix-layout")
        .unwrap();
    let components: Vec<_> = rows
        .iter()
        .filter(|row| row.kind == TreeKind::Component)
        .collect();
    assert_eq!(
        components
            .iter()
            .filter_map(|row| row.primary_id.as_deref())
            .collect::<Vec<_>>(),
        ids
    );
    assert!(components.iter().all(|row| row.level == layout.level + 1));
}

#[test]
fn split_halves_group_layouts_by_axis_and_hide_only_the_collapsed_side() {
    use boardstudio_model::mirrored_half::{MirrorDestination::SameBoardLayout, MirroredPair};
    use boardstudio_model::model::{Pose2, Vec2};

    let mut document = synthetic_outline_document();
    let mut right_matrix = document.matrices[0].clone();
    right_matrix.id = "paired".into();
    right_matrix.origin.x = 40.0;
    right_matrix.part_ids.clear();
    document.matrices.push(right_matrix);
    let mut right = document.layouts[0].clone();
    right.id = "paired-layout".into();
    right.matrix_ids = vec!["paired".into()];
    document.layouts.push(right);
    document.mirrored_pairs.push(MirroredPair {
        id: "split".into(),
        source: SameBoardLayout("matrix-layout".into()),
        destination: SameBoardLayout("paired-layout".into()),
        mapping: Pose2 {
            at: Vec2 { x: 40.0, y: 0.0 },
            rotation: 0.0,
        },
        overrides: vec![],
    });
    let rows = build_tree(
        &document,
        "main",
        Grouping::Column,
        &expanded_set(&["board:main", "half-group:main:Left half"]),
        &[],
        &[],
    );
    for (group_id, layout_id, open) in [
        ("half-group:main:Left half", "matrix-layout", false),
        ("half-group:main:Right half", "paired-layout", true),
    ] {
        let group = rows.iter().find(|row| row.id == group_id).unwrap();
        assert_eq!(group.expanded, Some(open));
        assert_eq!(
            group.context,
            Some(TreeContext::LayoutGroup {
                board_id: "main".into(),
                layout_ids: vec![layout_id.into()],
            })
        );
        let layout = rows
            .iter()
            .find(|row| row.id == format!("half:{layout_id}"));
        assert_eq!(layout.map(|row| row.level), open.then_some(group.level + 1));
    }
}

fn component_ids(rows: &[TreeItem]) -> Vec<&str> {
    rows.iter()
        .filter_map(|row| row.primary_id.as_deref())
        .collect()
}

#[test]
fn part_categories_keep_collapsed_headers_and_sort_visible_members() {
    let model = accepted_model(synthetic_outline_document(), "main");
    for (expanded, want_parts) in [
        (expanded_set(&["board:main"]), &[][..]),
        (
            expanded_set(&["board:main", "category:Switches"]),
            &[
                "matrix/matrix/r0c0",
                "matrix/matrix/r0c1",
                "main/RST",
                "main/SW1",
                "main/SW2",
            ][..],
        ),
    ] {
        let rows = grouped_part_tree(&model, &expanded);
        let headers: Vec<_> = rows
            .iter()
            .filter(|row| row.kind == TreeKind::Components)
            .map(|row| (row.id.as_str(), row.expanded))
            .collect();
        assert_eq!(
            headers,
            [
                ("category:Switches", Some(!want_parts.is_empty())),
                ("category:MCUs", Some(false)),
            ]
        );
        assert_eq!(component_ids(&rows), want_parts);
    }
}

#[test]
fn grouped_inventory_places_mixed_parts_under_their_own_categories() {
    use boardstudio_model::model::PartKind;

    let mut document = synthetic_outline_document();
    for (id, kind) in [
        ("rotary", PartKind::Encoder),
        ("usb", PartKind::Connector),
        ("diode", PartKind::Passive),
        ("led", PartKind::Passive),
        ("standoff", PartKind::Custom),
    ] {
        let mut definition = document.definitions[0].clone();
        definition.id = id.into();
        definition.kind = kind;
        document.definitions.push(definition);
        let mut part = document.parts[0].clone();
        part.id = id.into();
        part.definition_id = id.into();
        document.parts.push(part);
        document.boards[0].part_ids.push(id.into());
    }
    let model = accepted_model(document, "main");
    for (category, part_id) in [
        ("Encoders", "rotary"),
        ("Connectors", "usb"),
        ("Diodes", "diode"),
        ("LEDs", "led"),
        ("Other", "standoff"),
    ] {
        let disclosure = format!("category:{category}");
        let rows = grouped_part_tree(&model, &expanded_set(&["board:main", &disclosure]));
        assert_eq!(component_ids(&rows), [part_id], "{category}");
    }
}

#[test]
fn grouped_inventory_keeps_derived_mirror_members_in_their_source_category() {
    use boardstudio_model::mirrored_half::{MirrorDestination::SecondBoard, MirroredPair};
    use boardstudio_model::model::{Pose2, Vec2};
    use boardstudio_web_runtime::test_support::TestDoc;

    let mut document = TestDoc::new("mirrored-parts")
        .board("left", &["switch"])
        .board("right", &[])
        .part("switch", 0.0, 0.0)
        .build();
    document.mirrored_pairs.push(MirroredPair {
        id: "pair".into(),
        source: SecondBoard("left".into()),
        destination: SecondBoard("right".into()),
        mapping: Pose2 {
            at: Vec2 { x: 100.0, y: 0.0 },
            rotation: 0.0,
        },
        overrides: vec![],
    });
    let rows = grouped_part_tree(
        &accepted_model(document, "right"),
        &expanded_set(&["board:right", "category:Switches"]),
    );
    let category = rows
        .iter()
        .position(|row| row.id == "category:Switches")
        .unwrap();
    let ids = component_ids(&rows[category + 1..]);
    assert_eq!(ids.len(), 1);
    assert_ne!(
        ids[0], "switch",
        "the derived row must not select the source-board part"
    );
    assert_eq!(rows[category + 1].level, rows[category].level + 1);
}

#[test]
fn accepted_tree_source_invalidates_memo_on_snapshot_replacement() {
    let accepted = part_context_model().accepted.unwrap();
    let source = AcceptedSource(accepted.clone());
    assert!(source == AcceptedSource(accepted.clone()));

    let mut retokened = accepted.clone();
    retokened.token = SnapshotToken(2);
    let mut reopened = accepted.clone();
    reopened.session_epoch = SessionEpoch(2);
    let mut renamed = accepted.clone();
    Arc::make_mut(&mut renamed.document).boards[0].name = "Renamed board".into();
    let mut moved = accepted;
    Arc::make_mut(&mut moved.scene).matrix_scenes.clear();
    for replacement in [retokened, reopened, renamed, moved] {
        assert!(source != AcceptedSource(replacement));
    }
}

#[test]
fn retained_cell_survives_only_contexts_that_include_its_coordinates() {
    let matrix = || "matrix".into();
    let anchor = TreeCellAnchor {
        matrix_id: matrix(),
        row: 2,
        column: 3,
    };
    for (context, retained) in [
        (
            TreeContext::Matrix {
                matrix_id: matrix(),
            },
            true,
        ),
        (
            TreeContext::Row {
                matrix_id: matrix(),
                row: 2,
            },
            true,
        ),
        (
            TreeContext::Row {
                matrix_id: matrix(),
                row: 1,
            },
            false,
        ),
        (
            TreeContext::Column {
                matrix_id: matrix(),
                column: 3,
            },
            true,
        ),
        (
            TreeContext::Key {
                matrix_id: matrix(),
                row: 2,
                column: 3,
            },
            true,
        ),
        (
            TreeContext::Component {
                part_id: None,
                matrix_id: Some(matrix()),
                row: Some(2),
                column: Some(3),
                assembly_id: Some("diode".into()),
            },
            true,
        ),
        (
            TreeContext::Matrix {
                matrix_id: "other".into(),
            },
            false,
        ),
        (
            TreeContext::Board {
                board_id: "main".into(),
            },
            false,
        ),
    ] {
        assert_eq!(
            retained_coordinates(&context, &anchor),
            retained.then(|| (matrix(), 2, 3)),
            "{context:?}"
        );
    }
}

#[test]
fn part_selection_keeps_empty_cells_and_rejects_ambiguous_cells() {
    let cell = TreeContext::Key {
        matrix_id: "matrix".into(),
        row: 2,
        column: 3,
    };
    for (part_ids, expected) in [
        (&[][..], Some(cell.clone())),
        (&["switch"][..], Some(standalone_component("switch"))),
        (&["switch", "diode"][..], None),
    ] {
        let members: Vec<_> = part_ids.iter().map(|id| (*id).to_owned()).collect();
        assert_eq!(
            part_context(cell.clone(), &members),
            expected,
            "{part_ids:?}"
        );
    }
}
