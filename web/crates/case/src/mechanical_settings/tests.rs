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

#[cfg(not(target_arch = "wasm32"))]
mod render_tests {
    use super::*;
    use boardstudio_model::model::{BodyRole, HardwareConfiguration, PartDescriptor, Pose3, Vec2};
    use boardstudio_web_runtime::test_support::{TestDoc, default_mech_config};
    use boardstudio_web_ui_model::{state::use_reactive_slot, store::use_app_store_test_provider};
    use dioxus::core::{AttributeValue, DynamicNode, Mutation, TemplateNode, VNode};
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
        let basics_only = try_use_context::<bool>().unwrap_or(true);
        use_context_provider(|| store.instance_selection);
        boardstudio_web_ui_model::state::use_test_case_generation_state();
        rsx! {
            MechanicalSettings { basics_only }
            if !basics_only {
                crate::cad_presentation::CaseBuildReadinessCard { generation_ready: ready.get().unwrap() }
                crate::cad_presentation::CasePanel { generation_ready: ready.get(), show_inline_controls: true }
            }
        }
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

    fn attribute_values(edits: &[Mutation], name: &str) -> Vec<String> {
        edits
            .iter()
            .filter_map(|edit| match edit {
                Mutation::SetAttribute {
                    name: actual,
                    value: AttributeValue::Text(value),
                    ..
                } if actual == &name => Some(value.clone()),
                _ => None,
            })
            .collect()
    }

    fn contains_rendered_text(dom: &VirtualDom, node: &VNode, expected: &str) -> bool {
        fn static_text(nodes: &[TemplateNode], expected: &str) -> bool {
            nodes.iter().any(|node| match node {
                TemplateNode::Text { text } => *text == expected,
                TemplateNode::Element { children, .. } => static_text(children, expected),
                TemplateNode::Dynamic { .. } => false,
            })
        }
        static_text(node.template.roots, expected)
            || node
                .dynamic_nodes
                .iter()
                .enumerate()
                .any(|(index, child)| match child {
                    DynamicNode::Text(text) => text.value == expected,
                    DynamicNode::Component(child) => {
                        child.mounted_scope(index, node, dom).is_some_and(|scope| {
                            contains_rendered_text(dom, scope.root_node(), expected)
                        })
                    }
                    DynamicNode::Fragment(nodes) => nodes
                        .iter()
                        .any(|child| contains_rendered_text(dom, child, expected)),
                    DynamicNode::Placeholder(_) => false,
                })
    }

    #[test]
    fn auto_matrix_mounts_the_inspector_and_live_case_panel_without_a_hole_template() {
        let document = TestDoc::new("auto-matrix")
            .board("board", &["switch"])
            .part("switch", 20., 20.)
            .with(|doc| {
                doc.definitions[0].courtyard = vec![
                    Vec2 { x: -8., y: -8. },
                    Vec2 { x: 8., y: -8. },
                    Vec2 { x: 8., y: 8. },
                    Vec2 { x: -8., y: 8. },
                ];
                doc.matrices.push(serde_json::from_value(serde_json::json!({
                    "id": "matrix", "rows": 1, "columns": 1,
                    "pitch": {"x": 19., "y": 19.}, "origin": {"x": 20., "y": 20.},
                    "definitionId": doc.definitions[0].id, "boardId": "board", "partIds": ["switch"]
                })).unwrap());
            })
            .build();
        let runtime = Runtime::new().unwrap();
        runtime.open_project(document).unwrap();
        let before = runtime.model().accepted.unwrap();
        assert!(!before.scene.readiness.pcb);
        assert!(runtime.cad_scene().is_none());
        let ready = Rc::new(Cell::new(None));
        let mut dom = VirtualDom::new(settings_host);
        dom.provide_root_context(runtime.clone());
        dom.provide_root_context(ready.clone());
        dom.provide_root_context(false);
        dom.rebuild_to_vec();
        assert_eq!(ready.get(), Some(true));
        let rendered = |text| contains_rendered_text(&dom, dom.base_scope().root_node(), text);
        for required in [
            "Auto-generated defaults · edits save to project",
            "Disable mechanical stack",
            "Needs build",
            "JLC3DP STLs",
            "JLCCNC STEPs",
        ] {
            assert!(rendered(required), "missing {required:?}");
        }
        assert!(!rendered("Configure mechanical stack"));
        assert_eq!(runtime.model().accepted.unwrap().token, before.token);
        assert!(
            runtime
                .model()
                .accepted
                .unwrap()
                .document
                .mechanical
                .is_none()
        );
    }

    #[test]
    fn preset_and_port_requests_share_undo_and_preserve_auto_until_the_first_edit() {
        use boardstudio_application::{Scope, SnapshotToken};
        use boardstudio_model::model::{ManufacturingProcessProfile, PartGenerator, PartKind};
        let document = TestDoc::new("edit-auto")
            .board("board", &["mcu"])
            .part("mcu", 20., 20.)
            .with(|doc| {
                doc.definitions[0].kind = PartKind::Controller;
                doc.definitions[0].generator = Some(PartGenerator {
                    source: "ceoloide/mcu_nice_nano".into(),
                    version: "1".into(),
                    parameters: Default::default(),
                });
            })
            .build();
        let runtime = Runtime::new().unwrap();
        runtime.open_project(document).unwrap();
        let apply = |edit| {
            let accepted = runtime.model().accepted.unwrap();
            let scope: Scope = runtime.scope().unwrap();
            let token: SnapshotToken = accepted.token;
            let request = MechanicalSettingsRequest {
                identity: ScopedOwner::new(scope, token, accepted.document.revision),
                request_id: 1,
                field_id: "test".into(),
                edit: MechanicalSettingsEdit::Change(edit),
            };
            runtime
                .commit(
                    "mechanical-settings",
                    plan_patch(&request, None, &accepted).unwrap(),
                )
                .unwrap()
        };
        let preset = apply(MechanicalSettingsPatch::SetManufacturingPreset {
            part_id: "plate".into(),
            profile: ManufacturingProcessProfile::Jlc3dpSla,
        });
        let config = preset.document.mechanical.as_ref().unwrap();
        let plate = config
            .part_processes
            .as_ref()
            .unwrap()
            .iter()
            .find(|process| process.part_id == "plate")
            .unwrap();
        assert_eq!(
            (&plate.method, plate.material.as_str(), plate.profile),
            (
                &PlateMethod::Printed,
                "Resin",
                Some(ManufacturingProcessProfile::Jlc3dpSla)
            )
        );

        let port = apply(MechanicalSettingsPatch::SetAutoPortEnabled {
            part_id: "mcu".into(),
            enabled: false,
        });
        let disabled = port.document.mechanical.as_ref().unwrap();
        assert_eq!(disabled.disabled_auto_ports, ["mcu"]);
        assert!(disabled.closure_mounts.is_none());
        assert_eq!(
            runtime.undo().unwrap().document.mechanical.as_ref(),
            Some(config)
        );
        assert!(runtime.undo().unwrap().document.mechanical.is_none());
        assert_eq!(
            runtime.redo().unwrap().document.mechanical.as_ref(),
            Some(config)
        );
        assert_eq!(
            runtime.redo().unwrap().document.mechanical.as_ref(),
            Some(disabled)
        );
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

    #[test]
    fn ordinary_settings_edits_omit_the_mounting_hole_template() {
        use boardstudio_application::Scope;

        let document = TestDoc::new("hole-gating")
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 80.0, y: 60.0 })
            .with(|doc| {
                doc.mechanical = Some(default_mech_config("board"));
            })
            .build();
        let runtime = Runtime::new().unwrap();
        runtime.open_project(document).unwrap();
        let accepted = runtime.model().accepted.unwrap();
        let scope: Scope = runtime.scope().unwrap();
        let hole = boardstudio_web_runtime::test_support::block_on(
            crate::parts::load_mounting_hole_definition(),
        )
        .unwrap();
        let submitted_hole = |change: MechanicalSettingsPatch| {
            let request = MechanicalSettingsRequest {
                identity: ScopedOwner::new(
                    scope.clone(),
                    accepted.token,
                    accepted.document.revision,
                ),
                request_id: 1,
                field_id: "test".into(),
                edit: MechanicalSettingsEdit::Change(change),
            };
            let resolution = plan_patch(&request, Some(hole.clone()), &accepted)
                .unwrap()
                .resolve(&accepted);
            match resolution {
                boardstudio_application::Resolution::Submit(command) => match command.operation {
                    boardstudio_model::model::EditOperation::ApplyMechanicalEdit { edit } => {
                        edit.mounting_hole.is_some()
                    }
                    _ => panic!("expected a mechanical edit submission"),
                },
                _ => panic!("expected a submitted command"),
            }
        };
        assert!(
            !submitted_hole(MechanicalSettingsPatch::SetBatteryEnabled(true)),
            "an ordinary settings edit never adopts PCB holes as a side effect"
        );
        assert!(
            submitted_hole(MechanicalSettingsPatch::AddMount {
                collection: MechanicalMountCollection::Suspension,
            }),
            "an edit Core projects into generated holes carries the template"
        );
    }

    fn preview_host() -> Element {
        let configuration = use_context::<Rc<MechanicalConfiguration>>();
        let assembly = use_context::<Option<Rc<MechanicalAssembly>>>();
        rsx! { crate::mechanical_layers::StackupPreview { configuration, assembly } }
    }

    fn preview_descriptor(
        id: &str,
        label: &str,
        role: BodyRole,
        z_min: f64,
        z_max: f64,
        thickness: f64,
    ) -> PartDescriptor {
        PartDescriptor {
            id: id.into(),
            label: label.into(),
            role,
            z_min,
            z_max,
            thickness,
            pose: Pose3::IDENTITY,
            process_configurable: true,
            preset_configurable: !role.is_soft_element(),
            thickness_configurable: true,
            editable_fields: Vec::new(),
        }
    }

    #[test]
    fn stackup_preview_renders_descriptor_rows_sorted_with_role_attributes() {
        let configuration: Rc<MechanicalConfiguration> = Rc::new(default_mech_config("board"));
        let descriptors = vec![
            preview_descriptor(
                "weight-1",
                "Brass weight",
                BodyRole::Weight,
                -9.0,
                -5.0,
                3.0,
            ),
            preview_descriptor("layer-1", "Sandwich 1", BodyRole::MidLayer, 0.5, 1.5, 1.0),
            preview_descriptor("plate", "Plate", BodyRole::Plate, 3.5, 5.0, 1.5),
            preview_descriptor(
                "bottom",
                "Bottom case",
                BodyRole::BottomCase,
                -6.0,
                -3.0,
                3.0,
            ),
            preview_descriptor(
                "side-left",
                "Side panel",
                BodyRole::SidePanel,
                -3.0,
                -1.0,
                2.0,
            ),
            preview_descriptor("plate-foam", "Plate foam", BodyRole::Foam, 0.0, 3.0, 3.0),
            preview_descriptor("layer-2", "Sandwich 2", BodyRole::MidLayer, 1.5, 2.5, 1.0),
            preview_descriptor("top-case", "Top case", BodyRole::TopCase, 5.0, 12.0, 2.0),
        ];
        let mut assembly: MechanicalAssembly = serde_json::from_value(serde_json::json!({
            "revision": 1, "case": { "revision": 1, "bodies": [] },
            "stack": [], "suggestedMounts": [], "nominalPlateContours": [],
            "plateContours": [], "diagnostics": []
        }))
        .unwrap();
        assembly.part_descriptors = descriptors;
        let mut dom = VirtualDom::new(preview_host);
        dom.provide_root_context(configuration);
        dom.provide_root_context(Some(Rc::new(assembly)));
        let edits = dom.rebuild_to_vec().edits;
        assert_eq!(
            attribute_values(&edits, "data-layer"),
            [
                "Top case",
                "Plate",
                "Plate foam",
                "Sandwich 2",
                "Sandwich 1",
                "PCB",
                "Side panel",
                "Bottom case",
                "Brass weight",
            ]
        );
        assert_eq!(
            attribute_values(&edits, "data-role"),
            [
                "top-case",
                "plate",
                "foam",
                "mid-layer",
                "mid-layer",
                "pcb",
                "side-panel",
                "bottom-case",
                "weight",
            ]
        );
        assert_eq!(attribute_values(&edits, "viewBox"), ["0 0 240 228"]);
    }

    #[test]
    fn stackup_preview_falls_back_to_configuration_dimensions() {
        let configuration: Rc<MechanicalConfiguration> = Rc::new(default_mech_config("board"));
        let mut dom = VirtualDom::new(preview_host);
        dom.provide_root_context(configuration);
        dom.provide_root_context(None::<Rc<MechanicalAssembly>>);
        let edits = dom.rebuild_to_vec().edits;
        let layers = attribute_values(&edits, "data-layer");
        assert!(layers.contains(&"Plate".to_owned()));
        assert!(layers.contains(&"PCB".to_owned()));
        assert!(attribute_values(&edits, "data-role").is_empty());
    }

    fn findings_host() -> Element {
        let identity = use_signal(|| {
            ScopedOwner::new(
                Scope {
                    session_epoch: boardstudio_application::SessionEpoch(0),
                    scope_epoch: 0,
                    document_id: "doc".into(),
                    board_id: "board".into(),
                    instance_id: None,
                },
                SnapshotToken(0),
                1,
            )
        });
        let sequence = use_hook(|| CopyValue::new(0_u64));
        let on_request = use_callback(|_: MechanicalSettingsRequest| {});
        let send = Sender {
            identity: identity.into(),
            sequence,
            on_request,
        };
        let on_show = use_callback(|_: String| {});
        let findings = vec![Finding {
            id: "mechanical:dfm:wall:bottom".into(),
            severity: Severity::Error,
            scope: boardstudio_model::model::Scope::Case,
            message: "Wall is too thin.".into(),
            target_ids: Vec::new(),
        }];
        let quick_fixes: Rc<[DfmQuickFix]> = vec![
            DfmQuickFix {
                finding_id: "mechanical:dfm:wall:bottom".into(),
                part_id: "bottom".into(),
                field: MechanicalDimension::WallThickness,
                value: 1.2,
                label: "Set wall thickness to 1.20 mm".into(),
            },
            DfmQuickFix {
                finding_id: "mechanical:dfm:floor:plate".into(),
                part_id: "plate".into(),
                field: MechanicalDimension::PlateThickness,
                value: 2.0,
                label: "Set thickness to 2.00 mm".into(),
            },
        ]
        .into();
        rsx! {
            ManufacturingFindings { findings, quick_fixes, editable: true, send, on_show_finding: on_show }
        }
    }

    #[test]
    fn dfm_quick_fixes_render_typed_fix_buttons_only_for_their_finding() {
        let mut dom = VirtualDom::new(findings_host);
        dom.rebuild_to_vec();
        let rendered = |text| contains_rendered_text(&dom, dom.base_scope().root_node(), text);
        assert!(rendered("Set wall thickness to 1.20 mm"));
        assert!(!rendered("Set thickness to 2.00 mm"));
    }
}
