use super::*;
use crate::demo_projects::DEMO_PROJECTS;
use boardstudio_application::{SessionEpoch, SnapshotToken};
use boardstudio_web_runtime::test_support::empty_scene;

#[test]
fn split_42_projects_both_halves_with_role_palette() {
    let doc = DEMO_PROJECTS
        .iter()
        .find(|demo| demo.name == "Split 42")
        .unwrap()
        .document()
        .expect("build demo");
    let board_id = doc.boards[0].id.clone();
    let snap = AcceptedSnapshot {
        session_epoch: SessionEpoch(1),
        token: SnapshotToken(1),
        document: Arc::new(doc.clone()),
        scene: empty_scene(0),
    };
    let scope = Scope {
        session_epoch: SessionEpoch(1),
        scope_epoch: 0,
        document_id: doc.id.clone(),
        board_id: board_id.clone(),
        instance_id: None,
    };
    let caps = project(&snap, &scope, &board_id).unwrap();
    let map = crate::keymap::project(&snap, Some(&scope), &board_id, "base").unwrap();
    assert_eq!((caps.keys.len(), map.keys.len()), (42, 42));
    // Right-half keys exist only in the resolved document.
    let derived = caps
        .keys
        .iter()
        .filter(|key| !doc.parts.iter().any(|part| *part.id == *key.id))
        .count();
    assert_eq!(derived, 21);

    let by_legend = |legend: &str| {
        caps.keys
            .iter()
            .filter(|key| key.legend.as_ref() == legend)
            .map(|key| (key.color.to_string(), key.legend_color.to_string()))
            .collect::<Vec<_>>()
    };
    let pair = |legend: &str| {
        let all = by_legend(legend);
        assert!(!all.is_empty(), "no {legend} key");
        assert!(all.windows(2).all(|w| w[0] == w[1]), "{legend} is uniform");
        all[0].clone()
    };
    let (standard, homing, function) = (pair("Q"), pair("F"), pair("Tab"));
    assert!(standard != homing && standard != function && homing != function);
    // The right-half J is a mirrored key and carries the homing palette.
    assert_eq!(pair("J"), homing);

    assert_eq!(key_binding_label(None), None);
    assert_eq!(key_binding_label(Some(&KeyBinding::None)), None);
    assert_eq!(key_binding_label(Some(&KeyBinding::Transparent)), Some(""));
    assert_eq!(
        key_binding_label(Some(&KeyBinding::KeyPress {
            keycode: "N7".into()
        })),
        Some("7")
    );
    assert_eq!(
        key_binding_label(Some(&KeyBinding::KeyPress {
            keycode: "CUSTOM".into()
        })),
        Some("CUSTOM")
    );
}
