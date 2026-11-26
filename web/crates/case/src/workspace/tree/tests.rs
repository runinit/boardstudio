use super::*;
use boardstudio_web_runtime::test_support::TestDoc;

fn scope(board_id: &str, instance_id: Option<&str>) -> Scope {
    Scope {
        session_epoch: boardstudio_application::SessionEpoch(1),
        scope_epoch: 2,
        document_id: "d".into(),
        board_id: board_id.into(),
        instance_id: instance_id.map(str::to_owned),
    }
}

fn split_document() -> ProjectDoc {
    TestDoc::new("d")
        .board("main", &[])
        .with(|doc| {
            doc.hardware = Some(
                serde_json::from_value(serde_json::json!({
                    "topology": "split", "transport": "none",
                    "instances": [
                        { "id": "left", "name": "Left half", "boardId": "main", "half": "left",
                          "role": "central", "flipped": false },
                        { "id": "right", "name": "Right half", "boardId": "main", "half": "right",
                          "role": "peripheral", "flipped": false }
                    ],
                    "boards": [], "pairs": []
                }))
                .expect("split hardware parses"),
            );
        })
        .build()
}

#[test]
fn case_roots_are_hardware_instances_or_else_boards() {
    let split = case_roots(&split_document());
    let ids: Vec<_> = split
        .iter()
        .map(|root| {
            (
                root.id.as_str(),
                root.instance_id.as_deref(),
                root.board_id.as_str(),
            )
        })
        .collect();
    assert_eq!(
        ids,
        [
            ("left", Some("left"), "main"),
            ("right", Some("right"), "main")
        ]
    );
    let single = case_roots(&TestDoc::new("d").board("main", &[]).build());
    assert_eq!(
        (single[0].id.as_str(), single[0].instance_id.clone()),
        ("main", None)
    );
}

#[test]
fn roots_exist_only_on_their_own_board() {
    let doc = split_document();
    assert!(root_exists(&doc, "main", Some("left")));
    assert!(!root_exists(&doc, "other", Some("left")));
    assert!(!root_exists(&doc, "main", Some("gone")));
    assert!(root_exists(&doc, "main", None));
    assert!(!root_exists(&doc, "other", None));
}

#[test]
fn selecting_an_inactive_assembly_navigates_to_it() {
    let select = |scope: Scope, board: &str, instance: Option<&str>| {
        Some(TreeAction::SelectAssembly {
            scope,
            board_id: board.into(),
            instance_id: instance.map(str::to_owned),
        })
    };
    assert!(
        inactive_assembly_navigation(&select(scope("main", Some("left")), "main", Some("left")))
            .is_none()
    );
    let navigate =
        inactive_assembly_navigation(&select(scope("main", Some("left")), "main", Some("right")));
    assert!(matches!(
        navigate,
        Some(TreeAction::NavigateAssembly { board_id, instance_id, .. })
            if board_id == "main" && instance_id.as_deref() == Some("right")
    ));
    assert!(inactive_assembly_navigation(&None).is_none());
    let body = Some(TreeAction::SelectBody {
        scope: scope("main", None),
        body_id: "b".into(),
    });
    assert!(inactive_assembly_navigation(&body).is_none());
}

#[test]
fn assembly_display_scope_keeps_the_session_and_swaps_the_target() {
    let target = assembly_display_scope(&scope("main", Some("left")), "other", None);
    assert_eq!(target, scope("other", None));
}

#[test]
fn toggling_visibility_hides_then_restores_every_alias() {
    let mut display = CaseDisplay::default();
    toggle_visibility_value(&mut display, "pcb");
    assert!(!is_visible(&display, "pcb"));
    assert!(display.hidden.contains(&"Copper".to_owned()));
    // A partially hidden group is hidden completely before it is shown again.
    display.hidden.retain(|id| id != "Mask");
    toggle_visibility_value(&mut display, "pcb");
    assert!(display.hidden.contains(&"Mask".to_owned()));
    toggle_visibility_value(&mut display, "pcb");
    assert!(is_visible(&display, "pcb") && display.hidden.is_empty());
    toggle_visibility_value(&mut display, "plate");
    toggle_visibility_value(&mut display, "plate");
    assert!(is_visible(&display, "plate"));
}

#[test]
fn labels_trim_half_and_pcb_suffixes_and_name_known_layers() {
    assert_eq!(assembly_label("left half"), "Left");
    assert_eq!(assembly_label("Main PCB"), "Main");
    assert_eq!(assembly_label("main board"), "Main board");
    assert_eq!(assembly_label(""), "");
    assert_eq!(stack_label("retainer"), "Top case");
    assert_eq!(stack_label("middle-frame"), "Middle frame");
    assert_eq!(stack_label("custom"), "custom");
    use boardstudio_model::model::CaseKind;
    assert_eq!(
        [CaseKind::Plate, CaseKind::Tray, CaseKind::Lid].map(|kind| case_kind_label(&kind)),
        ["Plate", "Tray", "Lid"]
    );
}

#[test]
fn gasket_sides_follow_the_dominant_normal_axis() {
    let side = |x: f64, y: f64| {
        let mut support = test_gasket();
        support.normal = boardstudio_model::model::Vec2 { x, y };
        gasket_side(&support)
    };
    assert_eq!(
        [
            side(1.0, 0.2),
            side(-1.0, 0.2),
            side(0.2, 1.0),
            side(0.2, -1.0)
        ],
        ["Right", "Left", "Top", "Bottom"]
    );
}

fn test_gasket() -> MechanicalGasketSupport {
    use boardstudio_model::model::Vec2;
    MechanicalGasketSupport {
        id: "s".into(),
        fit_error: None,
        placement: None,
        region_id: "plate".into(),
        outline_key: "outer".into(),
        anchor: 0.0,
        at: Vec2 { x: 0.0, y: 0.0 },
        tangent: Vec2 { x: 1.0, y: 0.0 },
        normal: Vec2 { x: 0.0, y: 1.0 },
        length: 5.0,
        width: 1.0,
        z: 0.0,
        thickness: 1.0,
        pair_id: None,
        mirror_axis: None,
        unlinked: false,
    }
}
