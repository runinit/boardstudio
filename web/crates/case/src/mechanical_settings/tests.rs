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

#[cfg(not(target_arch = "wasm32"))]
mod render_tests {
    use super::*;
    use boardstudio_model::model::{HardwareConfiguration, Vec2};
    use boardstudio_web_runtime::test_support::{TestDoc, default_mech_config};
    use boardstudio_web_ui_model::{state::use_reactive_slot, store::use_app_store_test_provider};
    use dioxus::core::{AttributeValue, Mutation};
    use std::cell::Cell;

    fn settings_host() -> Element {
        let mut store = use_app_store_test_provider(use_context::<Rc<Runtime>>());
        let ready = use_context::<Rc<Cell<Option<bool>>>>();
        use_hook(move || store.workspace.set(Workspace::Case));
        let case_state = crate::workspace::use_case_workspace_state();
        let on_finding = use_callback(|_: String| {});
        let state = use_mechanical_settings(case_state, on_finding);
        assert!(state.status.as_ref().is_some_and(|status| status.editable));
        ready.set(Some(state.generation_ready));
        let slot = use_reactive_slot(state);
        use_context_provider(|| MechanicalSettingsSlot(slot));
        rsx! { MechanicalSettings { basics_only: true } }
    }

    fn mount_settings(transport: HardwareTransport, blocked: bool) -> (bool, Vec<Mutation>) {
        let mut configuration = default_mech_config("board");
        configuration.closure_mounts = Some(vec![]);
        configuration.opening_allowance = blocked.then_some(2.0);
        let document = TestDoc::new("mechanical-settings")
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 80.0, y: 60.0 })
            .with(|document| {
                document.hardware = Some(HardwareConfiguration {
                    transport,
                    ..HardwareConfiguration::default()
                });
                document.mechanical = Some(configuration);
            })
            .build();
        let runtime = Runtime::new().unwrap();
        runtime
            .open_project(document)
            .expect("the settings fixture opens");
        let (assembly, _) = runtime
            .resolve_accepted_mechanical_settings(
                runtime.model().accepted.unwrap(),
                runtime.scope().unwrap(),
            )
            .unwrap();
        assert_eq!(
            assembly.generation_blocked, blocked,
            "{:?}",
            assembly.diagnostics
        );
        let ready = Rc::new(Cell::new(None));
        let mut dom = VirtualDom::new(settings_host);
        dom.provide_root_context(runtime);
        dom.provide_root_context(ready.clone());
        let changes = dom.rebuild_to_vec();
        (
            ready.get().expect("settings state was projected"),
            changes.edits,
        )
    }

    #[test]
    fn wireless_disables_the_battery_toggle_on_an_editable_inspector() {
        for (transport, expected_disabled) in [
            (HardwareTransport::Wired, false),
            (HardwareTransport::Wireless, true),
        ] {
            let (_, edits) = mount_settings(transport, false);
            let checkbox = edits
                .iter()
                .find_map(|edit| match edit {
                    Mutation::SetAttribute {
                        name: "aria-label",
                        value: AttributeValue::Text(label),
                        id,
                        ..
                    } if label == "Include a battery" => Some(id),
                    _ => None,
                })
                .expect("the named battery toggle is rendered");
            assert_eq!(edits.iter().any(|edit| matches!(edit,
                Mutation::SetAttribute { name: "disabled", value: AttributeValue::Bool(true), id, .. }
                    if id == checkbox
            )), expected_disabled, "{transport:?}");
        }
    }

    #[test]
    fn blocked_mechanical_resolution_keeps_generation_unready() {
        assert!(mount_settings(HardwareTransport::Wired, false).0);
        assert!(!mount_settings(HardwareTransport::Wired, true).0);
    }
}
