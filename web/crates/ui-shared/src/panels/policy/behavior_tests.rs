use super::*;

#[test]
fn panel_width_clamps_to_shared_bounds_and_available_room() {
    for side in [PanelSide::Objects, PanelSide::Inspector] {
        for (requested, available, expected) in [
            (100.0, 1000.0, 328.0),
            (360.0, 1000.0, 360.0),
            (900.0, 1000.0, 640.0),
            (450.0, 350.0, 350.0),
            (450.0, 100.0, 328.0),
            (f64::NAN, 1000.0, 328.0),
        ] {
            assert_eq!(side.resize_width(requested, available), expected);
        }
    }
}

#[test]
fn legacy_panel_storage_decodes_modes_and_clamps_widths() {
    assert_eq!(
        [PanelSide::Objects, PanelSide::Inspector].map(PanelSide::storage_side),
        ["left", "right"]
    );
    for (mode, width, expected_mode, expected_width) in [
        ("collapsed", 9000.0, PanelMode::Collapsed, Some(640.0)),
        ("autohide", 10.0, PanelMode::Pinned, Some(328.0)),
        ("pinned", 420.0, PanelMode::Pinned, Some(420.0)),
        ("junk", f64::NAN, PanelMode::Pinned, None),
    ] {
        for side in [PanelSide::Objects, PanelSide::Inspector] {
            let decoded = decode_settings(side, Some(mode), Some(width));
            assert_eq!(
                (decoded.mode, decoded.width),
                (expected_mode, expected_width)
            );
        }
    }
}

#[test]
fn sheet_height_reserves_stage_space_and_fits_short_desks() {
    assert_eq!(initial_sheet_height(1200.0), 400.0);
    assert_eq!(initial_sheet_height(600.0), 270.0);
    assert_eq!(sheet_height_bounds(600.0, 600.0), (224.0, 408.0));
    assert_eq!(sheet_height_bounds(200.0, 400.0), (124.0, 124.0));
    assert_eq!(sheet_height_bounds(400.0, 450.0), (202.5, 248.0));
}

#[test]
fn sheet_height_storage_round_trips_and_rejects_invalid_values() {
    assert_eq!(encode_sheet_height(320.0).as_deref(), Some("320"));
    assert_eq!(encode_sheet_height(272.5).as_deref(), Some("272.5"));
    for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, -40.0] {
        assert_eq!(encode_sheet_height(invalid), None, "height {invalid}");
    }

    assert_eq!(decode_sheet_height(Some("320")), Some(320.0));
    assert_eq!(decode_sheet_height(Some("  272.5  ")), Some(272.5));
    for invalid in [
        None,
        Some(""),
        Some("   "),
        Some("tall"),
        Some("{\"height\":300}"),
        Some("NaN"),
        Some("inf"),
        Some("-inf"),
        Some("-40"),
        Some("0"),
    ] {
        assert_eq!(decode_sheet_height(invalid), None, "raw {invalid:?}");
    }

    for height in [224.0, 300.0, 408.0] {
        let encoded = encode_sheet_height(height).expect("finite positive height encodes");
        assert_eq!(decode_sheet_height(Some(&encoded)), Some(height));
    }
}

#[test]
fn sheet_height_resolves_into_live_viewport_bounds() {
    // (600.0 available, 600.0 viewport) bounds are (224.0, 408.0); default 270.0.
    assert_eq!(resolve_sheet_height(Some(300.0), 600.0, 600.0), 300.0);
    assert_eq!(resolve_sheet_height(Some(100.0), 600.0, 600.0), 224.0);
    assert_eq!(resolve_sheet_height(Some(900.0), 600.0, 600.0), 408.0);
    assert_eq!(resolve_sheet_height(Some(-50.0), 600.0, 600.0), 224.0);
    assert_eq!(resolve_sheet_height(Some(f64::NAN), 600.0, 600.0), 270.0);
    assert_eq!(resolve_sheet_height(None, 600.0, 600.0), 270.0);
    // Short desk: the default itself clamps into (124.0, 124.0).
    assert_eq!(resolve_sheet_height(None, 200.0, 400.0), 124.0);
    assert_eq!(resolve_sheet_height(Some(300.0), 200.0, 400.0), 124.0);
    assert_eq!(resolve_sheet_height(Some(50.0), 200.0, 400.0), 124.0);
}

#[test]
fn tree_selection_never_collapses_desktop_panel_or_steals_tree_focus() {
    use boardstudio_web_ui_model::tree::TreeContext;
    let board = TreeContext::Board {
        board_id: "board".into(),
    };
    let group = TreeContext::LayoutGroup {
        board_id: "board".into(),
        layout_ids: vec!["left".into()],
    };
    let part = TreeContext::Component {
        part_id: Some("k1".into()),
        matrix_id: None,
        row: None,
        column: None,
        assembly_id: None,
    };
    // Desktop: never closes Objects or collapses the unified right panel.
    assert_eq!(tree_selection_panel_update(&board, false), (false, false));
    assert_eq!(tree_selection_panel_update(&group, false), (false, false));
    assert_eq!(tree_selection_panel_update(&part, false), (false, false));
    assert!(!should_close_panels_on_matrix_place(false));

    // Compact sheet: groups/boards stay open without collapsing; leaf items open Inspect.
    assert_eq!(tree_selection_panel_update(&board, true), (false, false));
    assert_eq!(tree_selection_panel_update(&group, true), (false, false));
    assert_eq!(tree_selection_panel_update(&part, true), (true, true));
    assert!(should_close_panels_on_matrix_place(true));
}

#[test]
fn workspace_panel_tabs_map_semantic_labels_and_slot_indices() {
    let layout = WorkspacePanelTabs::layout();
    assert_eq!(layout.tabs[0].label, "Inspect");
    assert_eq!(layout.tabs[1].label, "Board");
    assert_eq!(layout.slot_index(PanelSide::Inspector), 0);
    assert_eq!(layout.slot_index(PanelSide::Objects), 1);
    assert_eq!(layout.slot_for(PanelSide::Objects).label, "Board");
    assert_eq!(layout.default_side, PanelSide::Inspector);

    let parts = WorkspacePanelTabs::parts();
    assert_eq!(parts.tabs[0].label, "Catalog");
    assert_eq!(parts.tabs[1].label, "Customize");
    assert_eq!(parts.slot_index(PanelSide::Objects), 0);
    assert_eq!(parts.slot_index(PanelSide::Inspector), 1);
    assert_eq!(parts.default_side, PanelSide::Objects);

    for (workspace, tabs) in [
        (Workspace::Layout, layout),
        (Workspace::Pcb, WorkspacePanelTabs::pcb()),
        (Workspace::Parts, parts),
    ] {
        assert_eq!(WorkspacePanelTabs::for_workspace(workspace), tabs);
        assert_eq!(default_panel_side(workspace), tabs.tabs[0].side);
    }
}
