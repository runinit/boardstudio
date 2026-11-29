use super::*;

#[test]
fn gasket_layers_are_the_group_or_a_known_support_side() {
    assert_eq!(gasket_support_id("gasket:s1:lower"), Some("s1"));
    assert_eq!(gasket_support_id("gasket:s1:middle"), None);
    assert_eq!(gasket_support_id("plate"), None);
    assert_eq!(gasket_group::<u8>(&[]), None);
    assert_eq!(gasket_group(&["s1"]), Some("gaskets"));
    let supports = ["s1".to_owned(), "s2".to_owned()];
    assert!(is_gasket_layer("gaskets", &supports, String::as_str));
    assert!(is_gasket_layer(
        "gasket:s2:upper",
        &supports,
        String::as_str
    ));
    assert!(!is_gasket_layer(
        "gasket:s3:upper",
        &supports,
        String::as_str
    ));
    assert!(!is_gasket_layer("gaskets", &[], String::as_str));
}

#[test]
fn a_saved_gasket_anchor_is_user_placed_with_its_measured_size() {
    use boardstudio_model::model::Vec2;
    let support = MechanicalGasketSupport {
        id: "s1".into(),
        fit_error: None,
        placement: None,
        region_id: "plate".into(),
        outline_key: "outer".into(),
        anchor: 0.25,
        at: Vec2 { x: 1.0, y: 2.0 },
        tangent: Vec2 { x: 1.0, y: 0.0 },
        normal: Vec2 { x: 0.0, y: 1.0 },
        length: 6.0,
        width: 2.0,
        z: 0.0,
        thickness: 1.0,
        pair_id: None,
        mirror_axis: None,
        unlinked: true,
    };
    let anchor = gasket_anchor(&support);
    assert_eq!(
        (
            anchor.id.as_str(),
            anchor.anchor,
            anchor.length,
            anchor.width
        ),
        ("s1", 0.25, Some(6.0), Some(2.0))
    );
    assert_eq!(anchor.placement, Some(GasketPlacement::User));
    assert!(anchor.unlinked);
}

#[test]
fn only_rejoin_and_mirror_link_patches_are_reviewed_link_actions() {
    let link = MechanicalSettingsPatch::RejoinFeatureMember {
        feature_id: "f".into(),
        instance_id: "i".into(),
        source_instance_id: "j".into(),
    };
    assert!(is_reviewed_link(&MechanicalSettingsEdit::Change(
        link.clone()
    )));
    assert!(is_reviewed_link(&MechanicalSettingsEdit::Reviewed {
        change: link,
        fingerprint: "fp".into()
    }));
    assert!(!is_reviewed_link(&MechanicalSettingsEdit::Change(
        MechanicalSettingsPatch::Enable
    )));
}

#[test]
fn closure_initialization_becomes_eligible_when_its_revision_finishes_saving() {
    let key = SourceKey {
        scope: Scope {
            session_epoch: boardstudio_application::SessionEpoch(1),
            scope_epoch: 0,
            document_id: "keyboard".into(),
            board_id: "board".into(),
            instance_id: None,
        },
        token: SnapshotToken(7),
        revision: 3,
        hole_loaded: true,
    };
    assert!(!closure_init_ready(
        &key,
        true,
        &Durability::Saving { revision: 3 }
    ));
    assert!(!closure_init_ready(
        &key,
        true,
        &Durability::Saved { revision: 2 }
    ));
    assert!(closure_init_ready(
        &key,
        true,
        &Durability::Saved { revision: 3 }
    ));
}
