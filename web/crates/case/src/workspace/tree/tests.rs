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
    let layer = Some(TreeAction::SelectLayer {
        scope: scope("main", None),
        layer_id: "plate".into(),
    });
    assert!(inactive_assembly_navigation(&layer).is_none());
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
fn labels_trim_half_and_pcb_suffixes_and_resolve_part_descriptors_by_role() {
    assert_eq!(assembly_label("left half"), "Left");
    assert_eq!(assembly_label("Main PCB"), "Main");
    assert_eq!(assembly_label("main board"), "Main board");
    assert_eq!(assembly_label(""), "");

    let custom = descriptor("brass-weight", "Rear Brass Weight", BodyRole::Weight);
    assert_eq!(descriptor_label(&custom), "Rear Brass Weight");

    let empty_label = descriptor("side-accent", "", BodyRole::SidePanel);
    assert_eq!(descriptor_label(&empty_label), "Side panel");
    assert_eq!(
        descriptor_label(&descriptor("badge-1", "", BodyRole::Badge)),
        "Badge"
    );
    assert_eq!(
        descriptor_label(&descriptor("usb-insert", "", BodyRole::PortInsert)),
        "Port insert"
    );
    assert_eq!(
        descriptor_label(&descriptor("standoff", "", BodyRole::Spacer)),
        "Spacer"
    );
    assert_eq!(
        descriptor_label(&descriptor("mid", "", BodyRole::MidLayer)),
        "Middle frame"
    );
}

#[test]
fn mechanical_rows_group_by_body_role_and_preserve_stable_ids() {
    let mut assembly: MechanicalAssembly = serde_json::from_value(serde_json::json!({
        "revision": 1,
        "case": { "revision": 1, "bodies": [] },
        "stack": [
            { "id": "pcb", "z": 0.0, "thickness": 1.6 },
            { "id": "battery", "z": -3.0, "thickness": 2.5 }
        ],
        "gasketSupports": [],
        "gasketTracks": [],
        "generatedHardware": [],
        "suggestedMounts": [],
        "nominalPlateContours": [],
        "plateContours": [],
        "diagnostics": [],
        "generationBlocked": false
    }))
    .expect("assembly parses");
    assembly.part_descriptors = vec![
        descriptor("top", "Top Case", BodyRole::TopCase),
        descriptor("mid", "Mid Layer", BodyRole::MidLayer),
        descriptor("plate", "Switch Plate", BodyRole::Plate),
        descriptor("bottom", "Bottom Case", BodyRole::BottomCase),
        descriptor("brass-weight", "Brass Weight", BodyRole::Weight),
        descriptor("left-side", "Left Side Panel", BodyRole::SidePanel),
        descriptor("logo-badge", "Logo Badge", BodyRole::Badge),
        descriptor("usb-port", "USB Insert", BodyRole::PortInsert),
        descriptor("pcb-spacer", "PCB Spacer", BodyRole::Spacer),
        descriptor("poron-foam", "Poron Plate Foam", BodyRole::Foam),
        descriptor("poron-strip", "Poron Strip", BodyRole::GasketElement),
    ];
    assembly.gasket_supports = vec![test_gasket()];

    let mut rows = Vec::new();
    let expanded = BTreeSet::new();
    let display = CaseDisplay::default();
    let live_bodies = BTreeSet::new();
    append_mechanical_rows(
        &mut rows,
        &assembly,
        &MechanicalRowContext {
            scope: &scope("main", None),
            display: &display,
            expanded_set: &expanded,
            active_layer: "brass-weight",
            prev_geom: false,
            live_body_ids: &live_bodies,
        },
    );

    let summary: Vec<(&str, &str, usize, bool)> = rows
        .iter()
        .map(|r| (r.id.as_str(), r.label.as_str(), r.level, r.selected))
        .collect();
    assert_eq!(
        summary,
        [
            ("case-group:main:enclosure", "Enclosure", 1, false),
            ("case-generated:top", "Top Case", 2, false),
            ("case-generated:mid", "Mid Layer", 2, false),
            ("case-generated:plate", "Switch Plate", 2, false),
            ("case-generated:bottom", "Bottom Case", 2, false),
            ("case-group:main:modules", "Modules & Attachments", 1, false),
            ("case-generated:brass-weight", "Brass Weight", 2, true),
            ("case-generated:left-side", "Left Side Panel", 2, false),
            ("case-generated:logo-badge", "Logo Badge", 2, false),
            ("case-generated:usb-port", "USB Insert", 2, false),
            ("case-generated:pcb-spacer", "PCB Spacer", 2, false),
            ("case-group:main:soft-elements", "Soft elements", 1, false),
            ("case-generated:poron-foam", "Poron Plate Foam", 2, false),
            ("case-generated:poron-strip", "Poron Strip", 2, false),
            ("case-gaskets:main", "Gaskets", 2, false),
            ("case-generated:battery", "Battery", 1, false),
        ]
    );
}

fn descriptor(id: &str, label: &str, role: BodyRole) -> PartDescriptor {
    PartDescriptor {
        id: id.into(),
        label: label.into(),
        role,
        z_min: 0.0,
        z_max: 2.0,
        thickness: 2.0,
        pose: Default::default(),
        process_configurable: false,
        preset_configurable: false,
        thickness_configurable: false,
        editable_fields: Vec::new(),
    }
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

#[test]
fn selecting_an_assembly_clears_only_its_own_layer() {
    let runtime = boardstudio_web_runtime::test_support::new_native_runtime();
    runtime.open_project(split_document()).unwrap();
    runtime
        .navigate("main".into(), Some("left".into()))
        .unwrap();
    let scope = runtime.scope().unwrap();
    let mut dom = VirtualDom::new(|| {
        let runtime = use_context::<Rc<Runtime>>();
        let mut store =
            boardstudio_web_ui_model::store::use_app_store_test_provider(runtime.clone());
        use_hook(move || store.workspace.set(Workspace::Case));
        let state = crate::workspace::use_case_workspace_state();
        let adapter = SelectionAdapter::new(use_signal(|| None), use_signal(|| None));
        let navigate = use_callback(|_| {});
        let select = use_callback(move |action| {
            apply_tree_action(action, store, &runtime, &adapter, state, navigate)
        });
        use_context_provider(|| select);
        rsx! {}
    });
    dom.provide_root_context(runtime);
    dom.rebuild_in_place();
    let state: CaseWorkspaceState = dom.runtime().consume_context(ScopeId::APP).unwrap();
    let select: EventHandler<TreeAction> = dom.runtime().consume_context(ScopeId::APP).unwrap();
    let action = TreeAction::SelectAssembly {
        board_id: scope.board_id.clone(),
        instance_id: scope.instance_id.clone(),
        scope: scope.clone(),
    };
    let mut peer = scope.clone();
    peer.instance_id = Some("right".into());
    let target = state.selection().target;
    target.select_layer(peer.clone(), "plate".into());
    select.call(action.clone());
    assert_eq!(target.layer_id(&peer), "plate");
    target.select_layer(scope, "pcb".into());
    select.call(action);
    assert!(target.layer.peek().is_none());
}
