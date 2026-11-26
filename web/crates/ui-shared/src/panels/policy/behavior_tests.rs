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
