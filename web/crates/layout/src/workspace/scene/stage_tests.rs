use super::live_hits::{
    MovedPart, component_z_band, layout_live_hits, mechanical_configuration, mirrored_footprint,
    moved_part_ids, moved_parts,
};
use super::stage_3d::{
    BoardWorldTransform, project_layout_parts, resolve_3d_part_selection_context,
};
use crate::objects::TreeContext;
use boardstudio_model::model::{ProjectDoc, SceneDelta, Vec2};
use boardstudio_web_ui_shared::viewport_3d::ProjectedPoint;

#[test]
fn projected_part_hits_keep_layout_selection_kind_and_board_scope() {
    use crate::objects::LayoutSelectionKind as Kind;
    use crate::workspace::test_support::{one_key_matrix, switch_document};

    let id = "matrix/grid/r0c0";
    let mut document = switch_document(
        "projected-pick",
        "Projected pick",
        &[id, "part", "elsewhere"],
    );
    let mut other = document.boards[0].clone();
    other.id = "other".into();
    other.part_ids = vec!["elsewhere".into()];
    document.boards[0].part_ids.retain(|id| id != "elsewhere");
    document.boards.push(other);
    document.matrices.push(one_key_matrix("grid", id, 0.0));
    let runtime = crate::ported_suite::open_runtime(document);
    let model = runtime.model();
    let grid = "grid".to_owned();
    let part = |id: &str| TreeContext::Component {
        part_id: Some(id.to_owned()),
        matrix_id: None,
        row: None,
        column: None,
        assembly_id: None,
    };
    let key = TreeContext::Key {
        matrix_id: grid.clone(),
        row: 0,
        column: 0,
    };
    let source = boardstudio_web_ui_model::tree::SelectionSource::new(&model).unwrap();
    for (kind, expected) in [
        (
            Kind::Matrix,
            TreeContext::Matrix {
                matrix_id: grid.clone(),
            },
        ),
        (
            Kind::Row,
            TreeContext::Row {
                matrix_id: grid.clone(),
                row: 0,
            },
        ),
        (
            Kind::Column,
            TreeContext::Column {
                matrix_id: grid.clone(),
                column: 0,
            },
        ),
        (Kind::Key, key.clone()),
        (Kind::Part, part(id)),
    ] {
        assert_eq!(
            resolve_3d_part_selection_context(&source, id, kind, None),
            Some((key.clone(), expected)),
        );
        assert_eq!(
            resolve_3d_part_selection_context(&source, "part", kind, None),
            Some((part("part"), part("part"))),
        );
    }
    assert!(resolve_3d_part_selection_context(&source, "elsewhere", Kind::Matrix, None).is_none());
}

#[test]
fn board_world_transform_roundtrips_pose_rotation_and_elevation() {
    let transform = BoardWorldTransform {
        origin: Vec2 { x: 25.0, y: -12.5 },
        rotation_deg: 37.0,
        elevation: 6.4,
    };
    let local = [14.0_f32, -8.5_f32, 1.6_f32];
    let world = transform.local_to_world(local);
    assert!((world[2] - 8.0).abs() < 1e-4);
    let back = transform.world_to_local(world);
    for i in 0..3 {
        assert!(
            (back[i] - local[i]).abs() < 1e-4,
            "axis {i}: expected {}, got {}",
            local[i],
            back[i]
        );
    }
}

#[test]
fn projection_preserves_alignment_when_height_or_visibility_is_missing() {
    let parts = ["offstage", "unknown", "behind", "visible"]
        .map(|id| (id.to_owned(), Vec2 { x: 2.0, y: 4.0 }));
    let height = |id: &str| (id != "unknown").then_some(3.0);
    let project = |points: &[[f32; 3]]| {
        assert_eq!(points, &[[2.0, 4.0, 3.0]; 3]);
        vec![
            ProjectedPoint {
                x: 120.0,
                y: 50.0,
                visible: true,
            },
            ProjectedPoint {
                x: 20.0,
                y: 50.0,
                visible: false,
            },
            ProjectedPoint {
                x: 30.0,
                y: 50.0,
                visible: true,
            },
        ]
    };
    assert_eq!(
        project_layout_parts(parts.into(), &height, &project, (100.0, 80.0)),
        vec![None, None, None, Some((30.0, 50.0))],
    );
}

fn live_bridge_document() -> ProjectDoc {
    use crate::workspace::test_support::switch_document;
    let mut document = switch_document("live-bridge", "Live bridge", &["a", "b"]);
    // Give the shared definition a real courtyard so footprints exist.
    document.definitions[0].courtyard = vec![
        Vec2 { x: -7.0, y: -7.0 },
        Vec2 { x: 7.0, y: -7.0 },
        Vec2 { x: 7.0, y: 7.0 },
        Vec2 { x: -7.0, y: 7.0 },
    ];
    document
}

fn live_bridge_configuration() -> boardstudio_model::model::MechanicalConfiguration {
    serde_json::from_value(serde_json::json!({
        "boardId": "board", "method": "printed",
        "architecture": serde_json::to_value(boardstudio_model::model::EnclosureArchitecture::plate_tab_gasket_default()).unwrap(),
        "plateThickness": 1.5, "plateFoamThickness": 0.0, "pcbThickness": 1.6,
        "bottomFoamThickness": 0.0, "bottomThickness": 3.0,
        "plateToPcb": 3.5, "wallThickness": 2.0, "clearance": 0.3,
        "mounts": [], "profiles": []
    }))
    .expect("MechanicalConfiguration parses")
}

fn scene_with_transforms(transforms: Vec<boardstudio_model::model::Transform>) -> SceneDelta {
    use boardstudio_model::model::Readiness;
    SceneDelta {
        module_scenes: vec![],
        revision: 1,
        transaction_id: String::new(),
        changed_ids: vec![],
        transforms,
        matrix_scenes: vec![],
        board_contours: vec![],
        board_readiness: vec![],
        board_outline_scenes: vec![],
        finding_markers: vec![],
        findings: vec![],
        readiness: Readiness {
            layout: true,
            outline: true,
            pcb: true,
            case_ready: true,
        },
    }
}

fn transform(id: &str, at: Vec2, rotation: f64) -> boardstudio_model::model::Transform {
    boardstudio_model::model::Transform {
        id: id.into(),
        pose: boardstudio_model::model::Pose2 { at, rotation },
    }
}

#[test]
fn moved_parts_read_preview_transforms_not_the_document() {
    let accepted = live_bridge_document();
    let configuration = live_bridge_configuration();
    let accepted_scene = scene_with_transforms(vec![]);
    // The preview document never moves mid-drag: identical scenes move
    // nothing even though a display preview is active.
    assert!(
        moved_parts(
            &accepted,
            &accepted_scene,
            &accepted_scene,
            &configuration,
            false
        )
        .is_empty()
    );
    assert!(moved_part_ids(&accepted, &accepted_scene, &accepted_scene).is_empty());

    let preview_scene =
        scene_with_transforms(vec![transform("a", Vec2 { x: 10.0, y: 20.0 }, 90.0)]);
    assert_eq!(
        moved_part_ids(&accepted, &accepted_scene, &preview_scene),
        ["a"]
    );
    let moved = moved_parts(
        &accepted,
        &accepted_scene,
        &preview_scene,
        &configuration,
        false,
    );
    assert_eq!(moved.len(), 1);
    let part = &moved[0];
    assert_eq!(part.part_id, "a");
    // Rotated 90° about the part origin then translated: local (7, -7)
    // lands at world (10 + 7, 20 + 7) = (17, 27).
    assert!(
        part.points
            .iter()
            .any(|point| (point.x - 17.0).abs() < 1e-9 && (point.y - 27.0).abs() < 1e-9),
        "courtyard must be posed in world space: {:?}",
        part.points
    );
    // The component target's footprint matches the display footprint on
    // an unflipped half but mirrors into the snapshot frame when flipped.
    let footprint = |moved: &[MovedPart]| match &moved[0].targets[0] {
        boardstudio_core_mechanical::mechanical::DragTarget::Component { footprint, .. } => {
            footprint.clone()
        }
        other => panic!("expected a component target: {other:?}"),
    };
    assert_eq!(footprint(&moved), part.points);
    let flipped = moved_parts(
        &accepted,
        &accepted_scene,
        &preview_scene,
        &configuration,
        true,
    );
    assert_eq!(
        flipped[0].points, part.points,
        "overlay stays in canvas frame"
    );
    assert_eq!(
        footprint(&flipped),
        mirrored_footprint(&part.points),
        "evaluation footprint mirrors into the flipped snapshot frame"
    );
}

#[test]
fn layout_live_hits_against_empty_snapshot_is_clear() {
    let accepted = live_bridge_document();
    let configuration = live_bridge_configuration();
    let accepted_scene = scene_with_transforms(vec![]);
    let preview_scene = scene_with_transforms(vec![transform("a", Vec2 { x: 10.0, y: 0.0 }, 0.0)]);
    let snapshot = boardstudio_core_mechanical::mechanical::LiveClearanceSnapshot::default();
    assert!(
        layout_live_hits(
            &snapshot,
            &accepted,
            &accepted_scene,
            &preview_scene,
            &configuration,
            false
        )
        .is_empty()
    );
}

#[test]
fn component_z_band_reserves_the_mounted_face() {
    use boardstudio_model::model::Side;
    let document = live_bridge_document();
    let configuration = live_bridge_configuration();
    let (part, definition) = (&document.parts[0], &document.definitions[0]);
    // Front: PCB top up to the plate cavity only — never the 30 mm /
    // keycap-envelope span that false-redded neighbouring keycaps.
    assert_eq!(
        component_z_band(part, definition, &configuration, Side::Front),
        (0.0, 3.5)
    );
    let (low, high) = component_z_band(part, definition, &configuration, Side::Back);
    assert!(
        (high + 1.6).abs() < 1e-9 && (low + 1.6 + 2.5).abs() < 1e-9,
        "back band is the unspecified under-PCB depth: ({low}, {high})"
    );
}

#[test]
fn mechanical_configuration_requires_a_configuration() {
    use boardstudio_application::{Scope, SessionEpoch};
    let scope = Scope {
        session_epoch: SessionEpoch(1),
        scope_epoch: 0,
        document_id: "live-bridge".into(),
        board_id: "board".into(),
        instance_id: None,
    };
    let mut document = live_bridge_document();
    assert!(mechanical_configuration(&document, &scope).is_none());
    document.mechanical = Some(
        serde_json::from_value(serde_json::json!({
            "boardId": "board", "method": "printed",
            "architecture": serde_json::to_value(boardstudio_model::model::EnclosureArchitecture::plate_tab_gasket_default()).unwrap(),
            "plateThickness": 1.5, "plateFoamThickness": 0.0, "pcbThickness": 1.6,
            "bottomFoamThickness": 0.0, "bottomThickness": 3.0,
            "plateToPcb": 3.5, "wallThickness": 2.0, "clearance": 0.3,
            "mounts": [], "profiles": []
        }))
        .expect("MechanicalConfiguration parses"),
    );
    assert_eq!(
        mechanical_configuration(&document, &scope).map(|c| c.pcb_thickness),
        Some(1.6)
    );
}

#[test]
fn primary_side_outline_contour_selection_filter() {
    use super::contour_is_primary_side;
    let rect = |x0: f64, x1: f64| {
        vec![
            Vec2 { x: x0, y: 0.0 },
            Vec2 { x: x1, y: 0.0 },
            Vec2 { x: x1, y: 50.0 },
            Vec2 { x: x0, y: 50.0 },
        ]
    };
    let left = rect(10.0, 90.0);
    let right = rect(150.0, 230.0);

    // Unsplit board: all non-hole outer contours are selectable.
    assert!(contour_is_primary_side(false, &left, None));
    assert!(contour_is_primary_side(false, &right, None));
    assert!(!contour_is_primary_side(true, &left, None));

    // Split board around axis x=120: only primary (left) outer contours are selectable.
    assert!(contour_is_primary_side(false, &left, Some(120.0)));
    assert!(!contour_is_primary_side(false, &right, Some(120.0)));
    assert!(!contour_is_primary_side(true, &left, Some(120.0)));
}

#[test]
fn svg_text_elements_counter_flip_y_up_canvas() {
    let sources = [
        (
            "workspace/canvas/layers.rs",
            include_str!("../canvas/layers.rs"),
        ),
        (
            "workspace/canvas/part_contents.rs",
            include_str!("../canvas/part_contents.rs"),
        ),
        ("workspace/scene/live_hits.rs", include_str!("live_hits.rs")),
        ("workspace/scene/overlays.rs", include_str!("overlays.rs")),
        (
            "outline/overlays.rs",
            include_str!("../../outline/overlays.rs"),
        ),
    ];
    for (name, src) in sources {
        let mut offset = 0;
        while let Some(rel) = src[offset..].find("text {") {
            let pos = offset + rel;
            let prev = src[..pos].chars().next_back();
            offset = pos + "text {".len();
            if prev.is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_') {
                continue;
            }
            let block = &src[pos..src.len().min(pos + 600)];
            assert!(
                block.contains("scale(1,-1)")
                    || block.contains("scale(-1,-1)")
                    || block.contains("upright_svg_text_transform"),
                "{name} contains an SVG `text {{ ... }}` block without counter-flip `scale(1,-1)` or `upright_svg_text_transform`"
            );
        }
    }
}
