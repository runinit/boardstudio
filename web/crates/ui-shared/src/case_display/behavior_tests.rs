use super::*;
use boardstudio_application::{Scope, SessionEpoch};

#[test]
fn display_preferences_follow_grouped_ids() {
    assert_eq!(preference_ids("gaskets"), ["Gaskets"]);
    assert_eq!(preference_ids("plate"), ["plate"]);
    assert_eq!(preference_ids("pcb").len(), 6);
    // Both sides of a gasket support share one preference, whichever side is named.
    for id in ["gasket:s1", "gasket:s1:upper", "gasket:s1:lower"] {
        assert_eq!(
            preference_ids(id),
            ["gasket:s1:lower", "gasket:s1:upper"],
            "{id}"
        );
    }
}

#[test]
fn colours_apply_to_every_alias_and_an_empty_value_clears_them() {
    let mut display = CaseDisplay::default();
    assert!(!display.has_color("pcb") && display.color("pcb").is_none());
    display.set_color("pcb", "#ff0000");
    assert!(display.has_color("pcb"));
    assert_eq!(display.color("pcb"), Some("#ff0000"));
    assert_eq!(
        display.colors.get("Copper").map(String::as_str),
        Some("#ff0000")
    );
    display.set_color("pcb", "");
    assert!(display.colors.is_empty());
}

#[test]
fn inspector_visibility_needs_every_alias_visible_but_the_tree_needs_only_one() {
    let display = CaseDisplay {
        hidden: vec!["gasket:s1:lower".into()],
        ..CaseDisplay::default()
    };
    assert!(is_visible(&display, "gasket:s1"));
    assert!(!is_inspector_visible(&display, "gasket:s1"));
    assert!(is_inspector_visible(&display, "plate"));
}

#[test]
fn storage_keys_are_per_document_and_per_instance_or_board() {
    let scope = |instance: Option<&str>| Scope {
        session_epoch: SessionEpoch(1),
        scope_epoch: 0,
        document_id: "doc".into(),
        board_id: "board".into(),
        instance_id: instance.map(str::to_owned),
    };
    assert_ne!(
        display_storage_key(&scope(None)),
        display_storage_key(&scope(Some("left")))
    );
    assert_eq!(
        display_storage_key(&scope(None)),
        display_storage_key(&scope(None))
    );
}
