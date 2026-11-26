use super::*;

#[test]
fn panel_widths_clamp_to_their_side_and_to_the_available_room() {
    assert_eq!(PanelSide::Objects.minimum_width(), 200.0);
    assert_eq!(PanelSide::Inspector.minimum_width(), 280.0);
    for (side, requested, available, expected) in [
        (PanelSide::Objects, 100.0, 1000.0, 200.0),
        (PanelSide::Objects, 300.0, 1000.0, 300.0),
        (PanelSide::Objects, 900.0, 1000.0, 420.0),
        (PanelSide::Inspector, 900.0, 1000.0, 480.0),
        // A narrow window caps the maximum but never below the minimum.
        (PanelSide::Inspector, 450.0, 350.0, 350.0),
        (PanelSide::Inspector, 450.0, 100.0, 280.0),
        (PanelSide::Objects, f64::NAN, 1000.0, 200.0),
    ] {
        assert_eq!(side.resize_width(requested, available), expected);
    }
    assert_eq!(
        [PanelSide::Objects, PanelSide::Inspector].map(PanelSide::storage_side),
        ["left", "right"]
    );
}

#[test]
fn stored_panel_modes_and_widths_decode_defensively() {
    assert_eq!(PanelMode::parse("collapsed"), Some(PanelMode::Collapsed));
    assert_eq!(PanelMode::parse("autohide"), Some(PanelMode::Pinned));
    assert_eq!(PanelMode::parse("sideways"), None);
    let decoded = decode_settings(PanelSide::Objects, Some("collapsed"), Some(9000.0));
    assert_eq!(
        (decoded.mode, decoded.width),
        (PanelMode::Collapsed, Some(420.0))
    );
    let fallback = decode_settings(PanelSide::Inspector, Some("junk"), Some(f64::NAN));
    assert_eq!((fallback.mode, fallback.width), (PanelMode::Pinned, None));
    assert_eq!(
        decode_settings(PanelSide::Inspector, None, Some(10.0)).width,
        Some(280.0)
    );
}
