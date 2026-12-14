use super::super::placement_session::{ConstructionFingerprint, build_regeneration_suggestions};
use super::*;
use crate::shared_viewer::{Viewport3dCommand, Viewport3dQueries};
use boardstudio_application::Resolution;
use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::{
    PlacementCandidate, PlacementGeometry, PlacementItem, PlacementObstacle, PlacementObstacleKind,
};
use boardstudio_model::model::{
    CaseClosureSpec, ClosureMount, ClosureMountKind, EditOperation, EnclosureArchitecture,
    HardwareConfiguration, MagneticRailAnchor, MechanicalGasketSupport, MechanicalGasketTrack,
    MechanicalMirrorPair, Mount, MountKind, PhysicalBoardInstance, ProjectDoc, SharedEnclosureSpec,
};
use boardstudio_web_runtime::captured_case::resolved_mechanical_cached;
use boardstudio_web_runtime::test_support::{TestDoc, default_mech_config, new_native_runtime};
use dioxus::core::VirtualDom;
use std::cell::RefCell;

fn placement_test_doc() -> ProjectDoc {
    let mut mech = default_mech_config("board");
    mech.mounts = vec![
        Mount {
            id: "m1".into(),
            kind: MountKind::Boss,
            at: Vec2 { x: 20.0, y: 20.0 },
            hole_diameter: 2.2,
            boss_diameter: Some(4.5),
            height: Some(3.0),
        },
        Mount {
            id: "m2".into(),
            kind: MountKind::Boss,
            at: Vec2 { x: 60.0, y: 40.0 },
            hole_diameter: 2.2,
            boss_diameter: Some(4.5),
            height: Some(3.0),
        },
    ];
    mech.closure_mounts = Some(vec![ClosureMount::new(
        ClosureMountKind::Screw,
        Mount {
            id: "closure-1".into(),
            kind: MountKind::Boss,
            at: Vec2 { x: 10.0, y: 50.0 },
            hole_diameter: 2.2,
            boss_diameter: Some(4.0),
            height: Some(3.0),
        },
    )]);
    TestDoc::new("placement-test")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 80.0, y: 60.0 })
        .with(|doc| {
            doc.mechanical = Some(mech);
        })
        .build()
}

fn mount_controller_dom() -> (VirtualDom, PlacementDraftController, Signal<TransientView>) {
    fn app() -> Element {
        let controller = use_placement_draft_controller();
        let transient = use_signal(TransientView::default);
        use_context_provider(|| controller);
        use_context_provider(|| transient);
        rsx! {}
    }
    let mut dom = VirtualDom::new(app);
    dom.rebuild_to_vec();
    let controller = dom.runtime().consume_context(ScopeId::APP).unwrap();
    let view = dom.runtime().consume_context(ScopeId::APP).unwrap();
    (dom, controller, view)
}

fn mock_bridge_with_pose(
    initial_pose: [f32; 7],
) -> (
    Viewport3dControlBridge,
    Rc<RefCell<Vec<Viewport3dCommand>>>,
    u64,
) {
    let commands = Rc::new(RefCell::new(Vec::new()));
    let pose_cell = Rc::new(RefCell::new(Some(initial_pose)));
    let bridge = Viewport3dControlBridge::default();
    let commands_clone = commands.clone();
    let pose_for_dispatch = pose_cell.clone();
    let pose_for_query = pose_cell.clone();
    let reg = bridge.register_viewport(Viewport3dQueries {
        dispatch: Rc::new(move |cmd| {
            if let Viewport3dCommand::SetPose(pose) = cmd {
                *pose_for_dispatch.borrow_mut() = Some(pose);
            }
            commands_clone.borrow_mut().push(cmd);
        }),
        project_points: Rc::new(|_| Vec::new()),
        canvas_css_size: Rc::new(|| (800.0, 600.0)),
        pick_at_client: Rc::new(|_, _| None),
        point_on_plane_at_client: Rc::new(|_, _, _| None),
        camera_pose: Rc::new(move || *pose_for_query.borrow()),
    });
    (bridge, commands, reg)
}

fn battery_test_doc() -> ProjectDoc {
    let mut doc = placement_test_doc();
    doc.mechanical.as_mut().unwrap().battery = Some(boardstudio_model::model::MechanicalBattery {
        cable_width: None,
        size: boardstudio_model::model::Vec3 {
            x: 20.0,
            y: 12.0,
            z: 4.0,
        },
        at: Vec2 { x: 40.0, y: 30.0 },
        cable_exit: Vec2 { x: 52.0, y: 30.0 },
        angle_deg: 0.0,
        recess_in_wedge: false,
        follow_underside: false,
        recess_in_floor: false,
        preset: None,
        placement: boardstudio_model::model::BatteryPlacement::Manual,
    });
    doc
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn placement_toolbar_switches_groups_without_losing_battery_edits_or_entry_view() {
    use crate::cad_presentation::{
        CasePlacementToolbarControls, CaseTransientView,
        test_support::{attribute_values, contains_rendered_text},
    };
    use crate::workspace::{CaseWorkspaceState, use_case_workspace_state};
    use boardstudio_web_ui_shared::tool_dock::ToolDock;
    fn app() -> Element {
        let runtime = use_context::<Rc<Runtime>>();
        use_case_workspace_state();
        let transient = use_signal(|| TransientView {
            show_hidden: true,
            ..Default::default()
        });
        use_context_provider(|| CaseTransientView(transient));
        let _ = crate::case_viewport::use_placement_mode_sync(
            &runtime.scope().unwrap(),
            transient,
            None,
        );
        rsx! { ToolDock { CasePlacementToolbarControls {} } }
    }
    let runtime = new_native_runtime();
    // A suspension screw and a flat battery both end at the PCB underside.
    // Use a perimeter rail and a gasket to exercise distinct slice heights.
    let mut doc = magnetic_rails_test_doc();
    doc.mechanical.as_mut().unwrap().battery = battery_test_doc().mechanical.unwrap().battery;
    runtime.open_project(doc).unwrap();
    let mut dom = VirtualDom::new(app);
    dom.provide_root_context(runtime.clone());
    dom.rebuild_to_vec();
    let controller: PlacementDraftController = dom.runtime().consume_context(ScopeId::APP).unwrap();
    let view = dom
        .runtime()
        .consume_context::<CaseTransientView>(ScopeId::APP)
        .unwrap()
        .0;
    let original = view();
    let mut edit = dom
        .runtime()
        .consume_context::<CaseWorkspaceState>(ScopeId::APP)
        .unwrap()
        .edit_mode();
    let flush = |dom: &mut VirtualDom| {
        let mut ids = vec![];
        for _ in 0..4 {
            crate::case_viewport::tests::run_queued_tasks(dom);
            ids.extend(attribute_values(
                &dom.render_immediate_to_vec().edits,
                "data-testid",
            ));
        }
        ids
    };
    flush(&mut dom);
    assert!(!contains_rendered_text(&dom, "Apply"));
    edit.set(Some(2));
    let ids = flush(&mut dom);
    assert_eq!(controller.selected_id().as_deref(), Some("battery"));
    for label in [
        "Slice layer",
        "−15°",
        "+15°",
        "Find thinner placement",
        "Height map",
        "No changes",
    ] {
        assert!(contains_rendered_text(&dom, label), "missing {label}");
    }
    assert_eq!(
        ids,
        [
            "battery-find-placement",
            "placement-apply",
            "placement-cancel"
        ]
    );
    let battery_z = view().section_z_mm.unwrap();
    assert_eq!(
        controller.with_session(|s| crate::case_live_preview::session_layer_slice_z_mm(s, None)),
        Some(Some(battery_z))
    );
    controller.rotate_battery_by(15.).unwrap();
    controller.toggle_layer_slice(Some(view));
    assert!(view().translucent_assembly && view().section_z_mm.is_none());
    edit.set(Some(1));
    let ids = flush(&mut dom);
    assert!(ids.iter().any(|id| id == "placement-suggest-locations"));
    assert!(!contains_rendered_text(&dom, "+15°"));
    let rail_id = controller.selected_id().unwrap();
    assert!(matches!(
        controller.candidate(&rail_id).unwrap().item,
        PlacementItem::MagneticRail { .. }
    ));
    assert!(contains_rendered_text(&dom, "Fill run") && contains_rendered_text(&dom, "Remove"));
    assert!(view().translucent_assembly);
    controller.toggle_layer_slice(Some(view));
    assert_ne!(view().section_z_mm.unwrap(), battery_z);
    controller.select_item(Some("battery".into()));
    flush(&mut dom);
    assert_eq!(view().section_z_mm, Some(battery_z));
    edit.set(Some(0));
    flush(&mut dom);
    let gasket_id = controller.selected_id().unwrap();
    assert!(matches!(
        controller.candidate(&gasket_id).unwrap().item,
        PlacementItem::GasketSupport { .. }
    ));
    assert_eq!(controller.with_session(|s| s.entry_edit_group), Some(0));
    edit.set(Some(2));
    flush(&mut dom);
    assert_eq!(controller.selected_id().as_deref(), Some("battery"));
    let battery = controller
        .with_session(|s| s.draft.battery().unwrap().clone())
        .unwrap();
    assert_eq!(battery.angle_deg, 15.);
    assert!(battery.cable_exit.y > battery.at.y);
    assert_eq!(view().section_z_mm, Some(battery_z));
    assert!(controller.handle_keydown("Escape", false, Some(view), None, Some(edit)));
    flush(&mut dom);
    assert_eq!(edit(), None);
    assert_eq!(view(), original);
    assert!(!controller.is_active());
    assert_eq!(
        runtime
            .model()
            .accepted
            .unwrap()
            .document
            .mechanical
            .as_ref()
            .unwrap()
            .battery
            .as_ref()
            .unwrap()
            .angle_deg,
        0.
    );
}

#[test]
fn instant_battery_move_and_yaw_commit_one_placement_edit_or_nothing() {
    use boardstudio_core_mechanical::mechanical::change::{BatteryChange, MechanicalChange};

    let runtime = new_native_runtime();
    runtime.open_project(centered_battery_doc()).unwrap();
    let scope = runtime.scope().unwrap();
    let (_dom, controller, view) = mount_controller_dom();
    let original = view();
    let pose = [5., 6., 30., 0., 0., 1., 1.];
    let (bridge, commands, _reg) = mock_bridge_with_pose(pose);
    let accepted = || runtime.model().accepted.unwrap();
    let start_revision = accepted().document.revision;
    let staged = |controller: PlacementDraftController| {
        controller
            .with_instant(|session| {
                session
                    .draft
                    .commit_edits(&session.base_draft, &session.target, None)
                    .unwrap()
            })
            .expect("instant drag in flight")
    };
    let battery = |controller: PlacementDraftController| match controller
        .candidate("battery")
        .unwrap()
        .item
    {
        PlacementItem::Battery { battery } => battery,
        other => panic!("expected the battery, got {other:?}"),
    };

    // Cancel discards the draft with zero revisions.
    controller
        .begin_instant(&accepted(), &scope, "battery", Some(view), Some(&bridge))
        .unwrap();
    assert!(
        !controller.is_active(),
        "an instant drag is not placement mode"
    );
    let mut moved = battery(controller);
    moved.at.x += 4.0;
    moved.cable_exit.x += 4.0;
    controller.set_battery(moved).unwrap();
    assert!(view().section_z_mm.is_some() && view().dim_non_selected);
    assert!(!view().show_companion_half);
    controller.discard_instant(Some(view), Some(&bridge));
    assert_eq!(view(), original);
    assert_eq!(
        commands.borrow().last(),
        Some(&Viewport3dCommand::SetPose(pose))
    );
    assert!(controller.with_instant(|_| ()).is_none());
    assert_eq!(accepted().document.revision, start_revision);

    // Releasing where the drag started commits nothing either.
    controller
        .begin_instant(&accepted(), &scope, "battery", Some(view), Some(&bridge))
        .unwrap();
    controller.set_battery(battery(controller)).unwrap();
    assert!(matches!(
        controller.commit_instant(&runtime, Some(view), Some(&bridge)),
        Ok(PlacementApplyOutcome::Unchanged)
    ));
    assert_eq!(accepted().document.revision, start_revision);

    for (dx, angle_deg) in [(4.0, 0.0), (0.0, 90.0)] {
        let revision = accepted().document.revision;
        controller
            .begin_instant(&accepted(), &scope, "battery", Some(view), Some(&bridge))
            .unwrap();
        let mut next = battery(controller);
        next.at.x += dx;
        next.angle_deg = angle_deg;
        next.cable_exit = Vec2 {
            x: next.at.x + 12.0 * angle_deg.to_radians().cos(),
            y: next.at.y + 12.0 * angle_deg.to_radians().sin(),
        };
        controller.set_battery(next.clone()).unwrap();
        let edits = staged(controller);
        assert_eq!(edits.len(), 1, "{edits:?}");
        assert!(matches!(
            &edits[0].change,
            MechanicalChange::Battery(BatteryChange::SetPlacement { at, angle_deg: Some(angle), .. })
                if *at == next.at && *angle == next.angle_deg
        ));
        assert!(matches!(
            controller.commit_instant(&runtime, Some(view), Some(&bridge)),
            Ok(PlacementApplyOutcome::Applied)
        ));
        assert!(controller.with_instant(|_| ()).is_none());
        assert_eq!(view(), original);
        assert_eq!(accepted().document.revision, revision + 1);
        let saved = accepted()
            .document
            .mechanical
            .clone()
            .unwrap()
            .battery
            .unwrap();
        assert_eq!((saved.at, saved.angle_deg), (next.at, next.angle_deg));
    }
}

#[test]
fn session_pins_and_nudges_do_not_mutate_project_doc_and_apply_is_single_undo() {
    type Bag = (
        PlacementDraftController,
        Signal<TransientView>,
        Viewport3dControlBridge,
        Rc<RefCell<Vec<Viewport3dCommand>>>,
        u64,
    );
    fn app() -> Element {
        let slot = use_context::<Rc<RefCell<Option<Bag>>>>();
        let controller = use_placement_draft_controller();
        let transient = use_signal(|| TransientView {
            show_hidden: true,
            ..TransientView::default()
        });
        let (bridge, cmds, reg) = mock_bridge_with_pose([10.0, 20.0, 50.0, 0.0, 0.0, 1.0, 1.0]);
        *slot.borrow_mut() = Some((controller, transient, bridge, cmds, reg));
        rsx! {}
    }

    let runtime = new_native_runtime();
    runtime.open_project(placement_test_doc()).unwrap();
    let scope = runtime.scope().unwrap();
    let initial_rev = runtime.model().accepted.as_ref().unwrap().document.revision;

    let bag_slot: Rc<RefCell<Option<Bag>>> = Rc::new(RefCell::new(None));
    let mut dom = VirtualDom::new(app);
    dom.provide_root_context(bag_slot.clone());
    dom.rebuild_to_vec();
    let (controller, transient_sig, bridge, commands, _reg) =
        bag_slot.borrow().as_ref().unwrap().clone();

    let hole = boardstudio_web_runtime::test_support::block_on(
        crate::parts::load_mounting_hole_definition(),
    )
    .unwrap();
    controller.set_mounting_hole(Some(hole));
    controller
        .enter(
            &runtime,
            &scope,
            1,
            Some(transient_sig),
            Some(&bridge),
            None,
        )
        .expect("enter succeeds");
    assert!(controller.is_active());
    assert!(transient_sig.read().section_z_mm.is_some());
    assert!(transient_sig.read().force_show_hardware);

    // Selecting m1 and nudging right (+0.1 mm) + Shift+Up (+1.0 mm).
    controller.select_item(Some("m1".into()));
    assert!(controller.handle_keydown(
        "ArrowRight",
        false,
        Some(transient_sig),
        Some(&bridge),
        None
    ));
    assert!(controller.handle_keydown("ArrowUp", true, Some(transient_sig), Some(&bridge), None));
    // Pin m2 manually without moving it.
    assert!(controller.toggle_pin("m2"));
    assert!(controller.candidate("m2").unwrap().pinned);

    let m1_draft = controller.candidate("m1").unwrap();
    assert!(m1_draft.pinned);
    assert!((m1_draft.item.at().x - 20.1).abs() < 1e-6);
    assert!((m1_draft.item.at().y - 21.0).abs() < 1e-6);

    // ProjectDoc must NOT have committed yet.
    assert_eq!(
        runtime.model().accepted.as_ref().unwrap().document.revision,
        initial_rev
    );

    // Regenerate unpinned keeps pinned m1 & m2 while re-seeding unpinned items.
    let accepted = runtime.model().accepted.clone().unwrap();
    controller
        .regenerate_unpinned(&accepted, &scope)
        .expect("regenerate succeeds");
    let m1_after_regen = controller.candidate("m1").unwrap();
    assert!((m1_after_regen.item.at().x - 20.1).abs() < 1e-6);
    assert!((m1_after_regen.item.at().y - 21.0).abs() < 1e-6);
    assert!(controller.candidate("m2").unwrap().pinned);

    // Apply commits all draft edits in one atomic revision & restores camera/transient.
    let outcome = controller
        .apply(&runtime, Some(transient_sig), Some(&bridge), None)
        .expect("apply succeeds");
    assert!(matches!(outcome, PlacementApplyOutcome::Applied));
    assert!(!controller.is_active());
    let after_apply = runtime.model().accepted.clone().unwrap();
    assert_eq!(after_apply.document.revision, initial_rev + 1);
    assert!(!transient_sig.read().translucent_assembly);
    assert!(transient_sig.read().show_hidden);
    assert!(commands.borrow().iter().any(|cmd| matches!(
        cmd,
        Viewport3dCommand::SetPose(p) if (p[0] - 10.0).abs() < 1e-5
    )));

    // Single Undo reverts the entire placement commit back to pre-placement coordinates.
    let undone = runtime.undo().expect("single undo succeeds");
    let undone_m1 = undone
        .document
        .mechanical
        .as_ref()
        .unwrap()
        .mounts
        .iter()
        .find(|m| m.id == "m1")
        .unwrap();
    assert!((undone_m1.at.x - 20.0).abs() < 1e-6);
    assert!((undone_m1.at.y - 20.0).abs() < 1e-6);
}

#[test]
fn external_undo_or_construction_change_marks_stale_and_blocks_apply() {
    let runtime = new_native_runtime();
    runtime.open_project(placement_test_doc()).unwrap();
    let scope = runtime.scope().unwrap();
    // Make an initial edit so Undo has a prior state to step back to.
    runtime
        .commit_with("shift wall", |accepted| {
            let mut doc = (*accepted.document).clone();
            doc.mechanical.as_mut().unwrap().wall_thickness += 0.5;
            Resolution::submit(
                vec!["board".into()],
                EditOperation::ReplaceDocument {
                    document: Box::new(doc),
                },
            )
        })
        .unwrap();

    let (_dom, controller, _view) = mount_controller_dom();
    let accepted_v2 = runtime.model().accepted.clone().unwrap();
    controller
        .enter_from_snapshot(&accepted_v2, &scope, 1, None)
        .expect("enter succeeds");
    let _ = controller.set_item_position("m1", Vec2 { x: 25.0, y: 25.0 });
    assert!(!controller.is_stale());

    // External Undo reverts revision -> draft must become stale & block Apply.
    let after_undo = runtime.undo().unwrap();
    let stale = controller
        .check_freshness(&after_undo, &scope)
        .expect("stale detected");
    assert!(stale.construction_changed);
    assert!(controller.is_stale());

    let apply_err = controller
        .apply(&runtime, None, None, None)
        .expect_err("stale draft refuses silent Apply");
    assert!(!apply_err.is_empty());
    assert!(
        controller.is_active(),
        "stale apply failure keeps draft open"
    );

    // Regenerate unpinned re-syncs against current accepted and preserves pinned m1.
    controller
        .regenerate_unpinned(&after_undo, &scope)
        .expect("regenerate recovers");
    assert!(!controller.is_stale());
    assert!((controller.candidate("m1").unwrap().item.at().x - 25.0).abs() < 1e-6);
}

#[test]
fn regenerate_unpinned_refreshes_half_label_and_part_references() {
    let runtime = new_native_runtime();
    let mut doc = placement_test_doc();
    doc = TestDoc::new("regen-metadata")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 80.0, y: 60.0 })
        .part("sw1", 30.0, 30.0)
        .with(|d| {
            d.mechanical = doc.mechanical.clone();
            d.hardware = Some(HardwareConfiguration {
                instances: vec![PhysicalBoardInstance {
                    id: "left".into(),
                    name: "Left Half".into(),
                    board_id: "board".into(),
                    half: "left".into(),
                    role: String::new(),
                    flipped: false,
                    controller_part_id: None,
                    mechanical: d.mechanical.clone(),
                    mechanical_disabled: false,
                    construction_ownership: Default::default(),
                    mechanical_identity_reservation: None,
                }],
                ..Default::default()
            });
        })
        .build();
    runtime.open_project(doc).unwrap();
    let left_scope = Scope {
        instance_id: Some("left".into()),
        ..runtime.scope().unwrap()
    };

    let (_dom, controller, _view) = mount_controller_dom();
    let accepted_v1 = runtime.model().accepted.clone().unwrap();
    controller
        .enter_from_snapshot(&accepted_v1, &left_scope, 1, None)
        .expect("enter succeeds");

    controller
        .with_session(|session| {
            assert_eq!(session.half_label, "Left Half");
            assert_eq!(
                session.part_references.get("sw1").map(String::as_str),
                Some("SW1")
            );
        })
        .unwrap();

    let accepted_v2 = runtime
        .commit_with("rename instance and part reference", |accepted| {
            let mut next = (*accepted.document).clone();
            next.hardware.as_mut().unwrap().instances[0].name = "Primary Left".into();
            next.parts
                .iter_mut()
                .find(|p| p.id == "sw1")
                .unwrap()
                .reference = "SW99".into();
            Resolution::submit(
                vec!["board".into()],
                EditOperation::ReplaceDocument {
                    document: Box::new(next),
                },
            )
        })
        .unwrap();

    controller
        .regenerate_unpinned(&accepted_v2, &left_scope)
        .expect("regenerate refreshes metadata");
    controller
        .with_session(|session| {
            assert_eq!(session.half_label, "Primary Left");
            assert_eq!(
                session.part_references.get("sw1").map(String::as_str),
                Some("SW99")
            );
        })
        .unwrap();
}

#[test]
fn escape_cancels_draft_without_committing_and_restores_transient_snapshot() {
    type Bag = (
        PlacementDraftController,
        Signal<TransientView>,
        Signal<Option<usize>>,
        Viewport3dControlBridge,
        Rc<RefCell<Vec<Viewport3dCommand>>>,
        u64,
    );
    fn app() -> Element {
        let slot = use_context::<Rc<RefCell<Option<Bag>>>>();
        let controller = use_placement_draft_controller();
        let transient = use_signal(TransientView::default);
        let edit_mode = use_signal(|| None::<usize>);
        let (bridge, cmds, reg) = mock_bridge_with_pose([5.0, 6.0, 30.0, 0.0, 0.0, 1.0, 1.0]);
        *slot.borrow_mut() = Some((controller, transient, edit_mode, bridge, cmds, reg));
        rsx! {}
    }

    let runtime = new_native_runtime();
    runtime.open_project(placement_test_doc()).unwrap();
    let scope = runtime.scope().unwrap();
    let initial_rev = runtime.model().accepted.as_ref().unwrap().document.revision;

    let bag_slot: Rc<RefCell<Option<Bag>>> = Rc::new(RefCell::new(None));
    let mut dom = VirtualDom::new(app);
    dom.provide_root_context(bag_slot.clone());
    dom.rebuild_to_vec();
    let (controller, transient_sig, mut edit_mode, bridge, commands, _reg) =
        bag_slot.borrow().as_ref().unwrap().clone();

    edit_mode.set(Some(1));
    controller
        .enter(
            &runtime,
            &scope,
            1,
            Some(transient_sig),
            Some(&bridge),
            None,
        )
        .unwrap();
    let _ = controller.set_item_position("m1", Vec2 { x: 30.0, y: 30.0 });
    assert!(transient_sig.read().section_z_mm.is_some());

    assert!(controller.handle_keydown(
        "Escape",
        false,
        Some(transient_sig),
        Some(&bridge),
        Some(edit_mode),
    ));
    assert!(!controller.is_active());
    assert_eq!(*edit_mode.read(), None);
    assert!(!transient_sig.read().translucent_assembly);
    assert!(!transient_sig.read().force_show_hardware);
    assert!(commands.borrow().iter().any(|cmd| matches!(
        cmd,
        Viewport3dCommand::SetPose(p) if (p[0] - 5.0).abs() < 1e-5
    )));
    assert_eq!(
        runtime.model().accepted.as_ref().unwrap().document.revision,
        initial_rev
    );
}

#[test]
fn mirrored_pair_scope_enables_companion_half_and_mirrored_evals() {
    type Bag = (PlacementDraftController, Signal<TransientView>);
    fn app() -> Element {
        let slot = use_context::<Rc<RefCell<Option<Bag>>>>();
        let controller = use_placement_draft_controller();
        let transient = use_signal(TransientView::default);
        *slot.borrow_mut() = Some((controller, transient));
        rsx! {}
    }

    use boardstudio_core_mechanical::mechanical::features;
    use boardstudio_model::model::{
        MechanicalConstructionOwnership, MechanicalFeature, MechanicalFeatureKind,
        MechanicalFeatureMember, MechanicalFeatureState, MechanicalFeatureValue,
    };

    let runtime = new_native_runtime();
    let mut doc = placement_test_doc();
    let base_mech = doc.mechanical.as_ref().unwrap().clone();
    let m1 = base_mech.mounts[0].clone();
    let m2 = base_mech.mounts[1].clone();
    let closure_1 = base_mech.closure_mounts.as_ref().unwrap()[0].clone();
    let mut member_mech = base_mech.clone();
    member_mech.mounts = Vec::new();
    member_mech.closure_mounts = Some(Vec::new());
    let construction = SharedEnclosureSpec::from_configuration(&member_mech);
    let linked_pair_feature =
        |id: &str, kind: MechanicalFeatureKind, feature_id: &str, value: MechanicalFeatureValue| {
            MechanicalFeature {
                id: id.into(),
                kind,
                author: "left".into(),
                value,
                members: vec![
                    MechanicalFeatureMember {
                        instance_id: "left".into(),
                        feature_id: feature_id.into(),
                        state: MechanicalFeatureState::Linked,
                    },
                    MechanicalFeatureMember {
                        instance_id: "right".into(),
                        feature_id: feature_id.into(),
                        state: MechanicalFeatureState::Linked,
                    },
                ],
            }
        };
    let hardware = HardwareConfiguration {
        instances: vec![
            PhysicalBoardInstance {
                id: "left".into(),
                name: "Left".into(),
                board_id: "board".into(),
                half: "left".into(),
                role: String::new(),
                flipped: false,
                controller_part_id: None,
                mechanical: Some(member_mech.clone()),
                mechanical_disabled: false,
                construction_ownership: MechanicalConstructionOwnership::Pair,
                mechanical_identity_reservation: None,
            },
            PhysicalBoardInstance {
                id: "right".into(),
                name: "Right".into(),
                board_id: "board".into(),
                half: "right".into(),
                role: String::new(),
                flipped: true,
                controller_part_id: None,
                mechanical: Some(member_mech),
                mechanical_disabled: false,
                construction_ownership: MechanicalConstructionOwnership::Pair,
                mechanical_identity_reservation: None,
            },
        ],
        pairs: vec![MechanicalMirrorPair {
            id: "pair".into(),
            members: ["left".into(), "right".into()],
            construction,
            mapping: boardstudio_model::model::Pose2 {
                at: Vec2 { x: 100.0, y: 0.0 },
                rotation: 0.0,
            },
            construction_source: "left".into(),
            halves: None,
            features: vec![
                linked_pair_feature(
                    "pair-m1",
                    MechanicalFeatureKind::Mount,
                    "m1",
                    MechanicalFeatureValue::Mount { mount: m1 },
                ),
                linked_pair_feature(
                    "pair-m2",
                    MechanicalFeatureKind::Mount,
                    "m2",
                    MechanicalFeatureValue::Mount { mount: m2 },
                ),
                linked_pair_feature(
                    "pair-closure-1",
                    MechanicalFeatureKind::ClosureMount,
                    "closure-1",
                    MechanicalFeatureValue::ClosureMount { closure: closure_1 },
                ),
            ],
        }],
        ..Default::default()
    };
    doc.hardware = Some(hardware);
    features::validate(&doc).expect("valid mirrored pair fixture");
    runtime.open_project(doc).unwrap();
    let left_scope = Scope {
        instance_id: Some("left".into()),
        ..runtime.scope().unwrap()
    };

    let bag_slot: Rc<RefCell<Option<Bag>>> = Rc::new(RefCell::new(None));
    let mut dom = VirtualDom::new(app);
    dom.provide_root_context(bag_slot.clone());
    dom.rebuild_to_vec();
    let (controller, transient_sig) = *bag_slot.borrow().as_ref().unwrap();

    controller
        .enter(&runtime, &left_scope, 1, Some(transient_sig), None, None)
        .expect("mirror enter succeeds");
    assert!(transient_sig.read().show_companion_half);
    let m1_eval = controller.evaluation_for("m1").expect("m1 evaluation");
    assert!(m1_eval.mirrored.is_some());
}

fn magnetic_rails_test_doc() -> ProjectDoc {
    use boardstudio_model::model::{GasketCarrier, GasketCompressionSpec, GasketStyle, PlateMode};

    let mut mech = default_mech_config("board");
    mech.architecture = EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Plate,
        plate_mode: PlateMode::Plated,
        compression: GasketCompressionSpec::poron_default(),
        closure: CaseClosureSpec::default_magnetic_rails(),
        tuning: Default::default(),
        pad: Default::default(),
        two_piece: None,
    };
    TestDoc::new("magnetic-rails-placement")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 180.0, y: 80.0 })
        .with(|doc| {
            doc.mechanical = Some(mech);
        })
        .build()
}

#[test]
fn rail_drag_nudge_resize_fill_remove_and_single_undo_apply() {
    type Bag = (
        PlacementDraftController,
        Signal<TransientView>,
        Viewport3dControlBridge,
        u64,
    );
    fn app() -> Element {
        let slot = use_context::<Rc<RefCell<Option<Bag>>>>();
        let controller = use_placement_draft_controller();
        let transient = use_signal(TransientView::default);
        let (bridge, _cmds, reg) = mock_bridge_with_pose([1.0, 2.0, 40.0, 0.0, 0.0, 1.0, 1.0]);
        *slot.borrow_mut() = Some((controller, transient, bridge, reg));
        rsx! {}
    }

    let runtime = new_native_runtime();
    runtime.open_project(magnetic_rails_test_doc()).unwrap();
    let scope = runtime.scope().unwrap();
    let initial_rev = runtime.model().accepted.as_ref().unwrap().document.revision;

    let bag_slot: Rc<RefCell<Option<Bag>>> = Rc::new(RefCell::new(None));
    let mut dom = VirtualDom::new(app);
    dom.provide_root_context(bag_slot.clone());
    dom.rebuild_to_vec();
    let (controller, transient_sig, bridge, _reg) = bag_slot.borrow().as_ref().unwrap().clone();

    controller
        .enter(
            &runtime,
            &scope,
            1,
            Some(transient_sig),
            Some(&bridge),
            None,
        )
        .expect("enter magnetic rail placement");

    let mut rails: Vec<_> = controller
        .candidates()
        .into_iter()
        .filter_map(|c| match c.item {
            PlacementItem::MagneticRail { rail } => Some(rail),
            _ => None,
        })
        .collect();
    rails.sort_by(|a, b| b.length.total_cmp(&a.length));
    assert!(rails.len() >= 2, "expected multiple resolved rails");
    let active_id = rails[0].id.clone();
    let removed_id = rails[1].id.clone();

    // Bounds & resize down to min_len + 0.5 mm.
    let (min_len, max_len, _curr_len) = controller
        .rail_length_bounds(&active_id)
        .expect("rail length bounds");
    assert!(max_len > min_len + 2.0);
    controller
        .set_rail_length(&active_id, min_len)
        .expect("set rail length");
    let resized = controller.candidate(&active_id).unwrap();
    let PlacementItem::MagneticRail { rail: r_resized } = &resized.item else {
        panic!("expected rail");
    };
    assert!(resized.pinned);
    assert!((r_resized.length - min_len).abs() < 1e-6);

    // Select and nudge along track direction (0.1 mm fine, 1.0 mm coarse).
    controller.select_item(Some(active_id.clone()));
    let before_nudge = controller.candidate(&active_id).unwrap().item.at();
    let (tx, ty) = {
        let PlacementItem::MagneticRail { rail } = &controller.candidate(&active_id).unwrap().item
        else {
            panic!("expected rail");
        };
        (rail.tangent.x, rail.tangent.y)
    };
    let (key_along, key_perp) = if tx.abs() >= ty.abs() {
        ("ArrowRight", "ArrowUp")
    } else {
        ("ArrowUp", "ArrowRight")
    };
    assert!(controller.handle_keydown(key_perp, false, Some(transient_sig), Some(&bridge), None));
    assert!(controller.error().is_some());
    assert_eq!(
        controller.candidate(&active_id).unwrap().item.at(),
        before_nudge
    );
    assert!(controller.handle_keydown(key_along, false, Some(transient_sig), Some(&bridge), None));
    assert!(controller.handle_keydown(key_along, true, Some(transient_sig), Some(&bridge), None));
    let after_nudge = controller.candidate(&active_id).unwrap().item.at();
    let moved_dist = (after_nudge.x - before_nudge.x).hypot(after_nudge.y - before_nudge.y);
    assert!(
        (moved_dist - 1.1).abs() < 1e-5,
        "expected 1.1 mm track-aligned nudge, got {moved_dist}"
    );

    // Fill run expands length back to clear span.
    controller.fill_rail_run(&active_id).expect("fill rail run");
    let PlacementItem::MagneticRail { rail: filled } =
        &controller.candidate(&active_id).unwrap().item
    else {
        panic!("expected rail");
    };
    assert!(filled.length > min_len + 1.0);

    // Remove rail suppresses it in draft & persists across single-Undo Apply.
    controller.remove_rail(&removed_id).expect("remove rail");
    assert!(controller.candidate(&removed_id).is_none());

    // Regenerate unpinned keeps pinned active_id & keeps removed_id absent.
    let accepted = runtime.model().accepted.clone().unwrap();
    controller
        .regenerate_unpinned(&accepted, &scope)
        .expect("regenerate succeeds");
    assert!(controller.candidate(&active_id).unwrap().pinned);
    assert!(
        controller.candidate(&removed_id).is_none(),
        "regenerate_unpinned must keep suppressed rail absent"
    );

    // Apply commits in one revision; suppressed rail stays absent; single Undo restores it.
    let outcome = controller
        .apply(&runtime, Some(transient_sig), Some(&bridge), None)
        .expect("apply succeeds");
    assert!(matches!(outcome, PlacementApplyOutcome::Applied));
    let after_apply = runtime.model().accepted.clone().unwrap();
    assert_eq!(after_apply.document.revision, initial_rev + 1);
    let (resolved_after, _) = resolved_mechanical_cached(&after_apply, &scope).unwrap();
    assert!(
        !resolved_after
            .magnetic_rails
            .iter()
            .any(|r| r.id == removed_id),
        "suppressed rail must remain removed after Apply"
    );
    assert_eq!(
        resolved_after
            .magnetic_rails
            .iter()
            .find(|r| r.id == active_id)
            .unwrap()
            .placement,
        Some(boardstudio_model::model::GasketPlacement::User)
    );

    let undone = runtime.undo().expect("single undo succeeds");
    let (resolved_undone, _) = resolved_mechanical_cached(&undone, &scope).unwrap();
    assert!(
        resolved_undone
            .magnetic_rails
            .iter()
            .any(|r| r.id == removed_id),
        "single Undo must restore suppressed rail"
    );
}

#[test]
fn construction_fingerprint_detects_magnetic_closure_and_rail_pin_changes() {
    let mut config = default_mech_config("board");
    config.architecture = EnclosureArchitecture::Gasket {
        style: boardstudio_model::model::GasketStyle::PoronStrip,
        carrier: boardstudio_model::model::GasketCarrier::Plate,
        plate_mode: boardstudio_model::model::PlateMode::Plated,
        compression: boardstudio_model::model::GasketCompressionSpec::poron_default(),
        closure: CaseClosureSpec::Magnets {
            diameter_mm: 3.0,
            depth_mm: 2.1,
            step_height_mm: 3.0,
            radial_clearance_mm: 0.2,
            min_per_half: 4,
        },
        tuning: Default::default(),
        pad: Default::default(),
        two_piece: None,
    };
    let base = ConstructionFingerprint::from_configuration(&config);

    let mut pinned_changed = config.clone();
    pinned_changed.pinned_closure_mount_ids = Some(vec!["closure-0".into()]);
    assert_ne!(
        base,
        ConstructionFingerprint::from_configuration(&pinned_changed)
    );

    let mut magnet_dim_changed = config.clone();
    if let EnclosureArchitecture::Gasket {
        closure: CaseClosureSpec::Magnets { diameter_mm, .. },
        ..
    } = &mut magnet_dim_changed.architecture
    {
        *diameter_mm = 4.0;
    }
    assert_ne!(
        base,
        ConstructionFingerprint::from_configuration(&magnet_dim_changed)
    );

    let mut rails_mode = config.clone();
    if let EnclosureArchitecture::Gasket { closure, .. } = &mut rails_mode.architecture {
        *closure = CaseClosureSpec::default_magnetic_rails();
    }
    let fp_rails = ConstructionFingerprint::from_configuration(&rails_mode);
    assert_ne!(base, fp_rails);

    let mut rails_anchor_changed = rails_mode;
    rails_anchor_changed.magnetic_rails = Some(vec![MagneticRailAnchor {
        id: "plate:rail:0".into(),
        region_id: "plate".into(),
        outline_key: "outer".into(),
        anchor: 0.25,
        length: Some(20.0),
        placement: Some(boardstudio_model::model::GasketPlacement::User),
        unlinked: false,
        suppressed: false,
    }]);
    assert_ne!(
        fp_rails,
        ConstructionFingerprint::from_configuration(&rails_anchor_changed)
    );
}

#[test]
fn o_ring_fill_rail_run_ignores_gasket_support_spans() {
    use boardstudio_model::model::{GasketCarrier, GasketStyle, PlateMode};
    type HarnessBag = (PlacementDraftController, Signal<TransientView>);
    type HarnessSlot = Rc<RefCell<Option<HarnessBag>>>;

    fn app() -> Element {
        let slot = use_context::<HarnessSlot>();
        let controller = use_placement_draft_controller();
        let transient = use_signal(TransientView::default);
        *slot.borrow_mut() = Some((controller, transient));
        rsx! {}
    }

    let mut doc = magnetic_rails_test_doc();
    let mech = doc.mechanical.as_mut().unwrap();
    mech.architecture = EnclosureArchitecture::Gasket {
        style: GasketStyle::ORing,
        carrier: GasketCarrier::Pcb,
        plate_mode: PlateMode::Plateless,
        compression: boardstudio_model::model::GasketCompressionSpec::poron_default(),
        closure: CaseClosureSpec::default_magnetic_rails(),
        tuning: Default::default(),
        pad: Default::default(),
        two_piece: None,
    };

    let runtime = new_native_runtime();
    runtime.open_project(doc).unwrap();
    let scope = runtime.scope().unwrap();

    let bag_slot: HarnessSlot = Rc::new(RefCell::new(None));
    let mut dom = VirtualDom::new(app);
    dom.provide_root_context(bag_slot.clone());
    dom.rebuild_to_vec();
    let (controller, transient_sig) = *bag_slot.borrow().as_ref().unwrap();

    controller
        .enter(&runtime, &scope, 1, Some(transient_sig), None, None)
        .expect("enter O-ring magnetic rail placement");

    assert!(
        controller
            .candidates()
            .iter()
            .any(|c| matches!(c.item, PlacementItem::GasketSupport { .. })),
        "O-ring assembly should carry nominal retainer candidates"
    );
    let active_id = controller
        .candidates()
        .into_iter()
        .find_map(|c| match c.item {
            PlacementItem::MagneticRail { rail } => Some(rail.id),
            _ => None,
        })
        .expect("O-ring magnetic rail candidate");
    let (min_len, max_len, _curr_len) = controller
        .rail_length_bounds(&active_id)
        .expect("rail bounds");
    assert!(max_len > min_len + 2.0);
    controller
        .set_rail_length(&active_id, min_len)
        .expect("set rail length");
    controller.fill_rail_run(&active_id).expect("fill rail run");
    let PlacementItem::MagneticRail { rail: filled } =
        &controller.candidate(&active_id).unwrap().item
    else {
        panic!("expected magnetic rail");
    };
    assert!(
        (filled.length - max_len).abs() < 1e-5,
        "expected O-ring fill_rail_run to span full run ({max_len}), got {}",
        filled.length
    );
}

#[test]
fn regeneration_suggestions_fall_back_to_current_suggested_mounts_for_foreign_only_closures() {
    use boardstudio_model::model::{GasketCarrier, GasketStyle, PlateMode};

    let mut config = default_mech_config("board");
    config.architecture = EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Plate,
        plate_mode: PlateMode::Plated,
        compression: boardstudio_model::model::GasketCompressionSpec::poron_default(),
        closure: CaseClosureSpec::Magnets {
            diameter_mm: 3.0,
            depth_mm: 2.1,
            step_height_mm: 3.0,
            radial_clearance_mm: 0.2,
            min_per_half: 4,
        },
        tuning: Default::default(),
        pad: Default::default(),
        two_piece: None,
    };
    // Saved closure_mounts holds only a foreign screw entry (wrong closure kind).
    config.closure_mounts = Some(vec![ClosureMount::new(
        ClosureMountKind::GasketScrew,
        Mount {
            id: "closure:outline-0:0".into(),
            at: Vec2 { x: 10.0, y: 10.0 },
            kind: MountKind::Boss,
            hole_diameter: 2.2,
            boss_diameter: Some(4.5),
            height: Some(3.0),
        },
    )]);
    let doc = TestDoc::new("regen-foreign-fallback")
        .board("board", &[])
        // Empty contours ensure the fresh regeneration resolve is blocked with no suggestions.
        .with(|doc| doc.mechanical = Some(config.clone()))
        .build();
    let fallback_mount = ClosureMount::new(
        ClosureMountKind::Magnet,
        Mount {
            id: "magnet:outline-0:0".into(),
            at: Vec2 { x: 20.0, y: 5.0 },
            kind: MountKind::Hole,
            hole_diameter: 3.1,
            boss_diameter: Some(6.0),
            height: None,
        },
    );
    let mut current_assembly =
        boardstudio_core_mechanical::mechanical::profiles::empty_assembly(doc.revision, &[]);
    current_assembly.suggested_mounts = vec![fallback_mount.clone()];

    let (suggestions, _) =
        build_regeneration_suggestions(&doc, &[], &config, &current_assembly, &[]);
    let closure_ids: Vec<String> = suggestions
        .into_iter()
        .filter_map(|item| match item {
            PlacementItem::Mount {
                mount,
                collection: Collection::Closure,
            } => Some(mount.id),
            _ => None,
        })
        .collect();
    assert_eq!(closure_ids, vec![fallback_mount.mount.id]);
}

#[test]
fn gasket_length_edit_preserves_mirror_link_validates_and_commits_single_undo() {
    use boardstudio_model::model::{GasketCarrier, GasketStyle, PlateMode};
    type Bag = (
        PlacementDraftController,
        Signal<TransientView>,
        Viewport3dControlBridge,
        u64,
    );
    fn app() -> Element {
        let slot = use_context::<Rc<RefCell<Option<Bag>>>>();
        let controller = use_placement_draft_controller();
        let transient = use_signal(TransientView::default);
        let (bridge, _cmds, reg) = mock_bridge_with_pose([1.0, 2.0, 40.0, 0.0, 0.0, 1.0, 1.0]);
        *slot.borrow_mut() = Some((controller, transient, bridge, reg));
        rsx! {}
    }

    let mut mech = default_mech_config("board");
    mech.architecture = EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Plate,
        plate_mode: PlateMode::Plated,
        compression: boardstudio_model::model::GasketCompressionSpec::poron_default(),
        closure: CaseClosureSpec::default_screws(),
        tuning: Default::default(),
        pad: Default::default(),
        two_piece: None,
    };
    let doc = TestDoc::new("gasket-length-controller")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 140.0, y: 80.0 })
        .with(|doc| doc.mechanical = Some(mech))
        .build();

    let runtime = new_native_runtime();
    runtime.open_project(doc).unwrap();
    let scope = runtime.scope().unwrap();
    let initial_rev = runtime.model().accepted.as_ref().unwrap().document.revision;

    let bag_slot: Rc<RefCell<Option<Bag>>> = Rc::new(RefCell::new(None));
    let mut dom = VirtualDom::new(app);
    dom.provide_root_context(bag_slot.clone());
    dom.rebuild_to_vec();
    let (controller, transient_sig, bridge, _reg) = bag_slot.borrow().as_ref().unwrap().clone();

    controller
        .enter(
            &runtime,
            &scope,
            0,
            Some(transient_sig),
            Some(&bridge),
            None,
        )
        .expect("enter Edit gaskets");

    let mut supports: Vec<_> = controller
        .candidates()
        .into_iter()
        .filter_map(|c| match c.item {
            PlacementItem::GasketSupport { support } => Some(support),
            _ => None,
        })
        .collect();
    assert!(!supports.is_empty());

    // Wire a linked pair inside the draft if the rectangular fixture starts unlinked.
    let primary_id = supports[0].id.clone();
    let initial_len = supports[0].length;
    let pair_id = supports
        .iter()
        .find(|s| s.id != primary_id)
        .map(|s| s.id.clone());
    if let Some(pid) = pair_id.as_ref() {
        let axis = 70.0;
        supports[0].pair_id = Some(pid.clone());
        supports[0].mirror_axis = Some(axis);
        if let Some(partner) = supports.iter_mut().find(|s| s.id == *pid) {
            partner.pair_id = Some(primary_id.clone());
            partner.mirror_axis = Some(axis);
        }
        for s in supports.iter().take(2) {
            assert!(controller.restore_candidate(PlacementCandidate {
                item: PlacementItem::GasketSupport { support: s.clone() },
                pinned: false,
            }));
        }
    }

    // Invalid lengths are safely rejected without mutating draft or pinning.
    for bad in [f64::NAN, f64::INFINITY, -10.0, 0.0, 10.0, 15.0, 25.0, 1e9] {
        assert!(
            controller
                .set_gasket_support_length(&primary_id, bad)
                .is_err(),
            "expected {bad} mm to fail validation"
        );
        assert!(controller.gasket_length_error(&primary_id).is_some());
        assert!(!controller.candidate(&primary_id).unwrap().pinned);
    }

    // Valid edit updates primary + linked partner, updates evaluation geometry, and clears error.
    let next_len = if (initial_len - 20.0).abs() > 1e-6 {
        20.0
    } else {
        30.0
    };
    controller
        .set_gasket_support_length(&primary_id, next_len)
        .expect("valid cut length");
    assert!(controller.gasket_length_error(&primary_id).is_none());
    let updated = controller.candidate(&primary_id).unwrap();
    assert!(updated.pinned);
    let PlacementItem::GasketSupport { support: s1 } = &updated.item else {
        panic!("expected gasket support");
    };
    assert!((s1.length - next_len).abs() < 1e-6);
    let eval_geom = controller
        .evaluation_for(&primary_id)
        .and_then(|e| e.geometry);
    match eval_geom {
        Some(PlacementGeometry::GasketSolid(solid)) => {
            assert!((solid.length - next_len).abs() < 1e-6);
        }
        other => panic!("expected GasketSolid geometry, got {other:?}"),
    }
    if let Some(pid) = pair_id.as_ref() {
        let partner_cand = controller.candidate(pid).unwrap();
        let PlacementItem::GasketSupport { support: s2 } = &partner_cand.item else {
            panic!("expected partner gasket support");
        };
        assert!(
            (s2.length - next_len).abs() < 1e-6,
            "linked partner must resize with primary"
        );
    }

    // Unlinking inside the active session isolates subsequent length edits.
    if let Some(pid) = pair_id.as_ref() {
        controller
            .unlink_gasket_support(&primary_id)
            .expect("unlink inside placement session");
        let solo_len = next_len + 10.0;
        controller
            .set_gasket_support_length(&primary_id, solo_len)
            .expect("valid solo cut length");
        let PlacementItem::GasketSupport { support: s1_solo } =
            &controller.candidate(&primary_id).unwrap().item
        else {
            panic!("expected primary support");
        };
        let PlacementItem::GasketSupport { support: s2_after } =
            &controller.candidate(pid).unwrap().item
        else {
            panic!("expected partner support");
        };
        assert!((s1_solo.length - solo_len).abs() < 1e-6);
        assert!((s2_after.length - next_len).abs() < 1e-6);
    }

    // Apply commits in one revision, and single Undo reverts all gasket changes.
    let outcome = controller
        .apply(&runtime, Some(transient_sig), Some(&bridge), None)
        .expect("apply gasket length edits");
    assert!(matches!(outcome, PlacementApplyOutcome::Applied));
    let after_apply = runtime.model().accepted.clone().unwrap();
    assert_eq!(after_apply.document.revision, initial_rev + 1);
    let (resolved_after, _) = resolved_mechanical_cached(&after_apply, &scope).unwrap();
    let saved_primary = resolved_after
        .gasket_supports
        .iter()
        .find(|s| s.id == primary_id)
        .unwrap();
    let expected_after = if pair_id.is_some() {
        next_len + 10.0
    } else {
        next_len
    };
    assert!((saved_primary.length - expected_after).abs() < 1e-6);

    let undone = runtime.undo().expect("single undo succeeds");
    let (resolved_undone, _) = resolved_mechanical_cached(&undone, &scope).unwrap();
    let reverted_primary = resolved_undone
        .gasket_supports
        .iter()
        .find(|s| s.id == primary_id)
        .unwrap();
    assert!((reverted_primary.length - initial_len).abs() < 1e-6);
}

#[test]
fn rail_nudge_mirror_and_unsnapped_magnet_errors_surface_clear_messages() {
    use boardstudio_model::model::{GasketCarrier, GasketStyle, Mount, MountKind, PlateMode};

    // 1. Rail length, perpendicular nudge, and fill_rail_run failure reasons.
    let (_dom, mut controller, _view) = mount_controller_dom();

    let runtime = new_native_runtime();
    let mut short_doc = magnetic_rails_test_doc();
    if let EnclosureArchitecture::Gasket {
        closure:
            CaseClosureSpec::MagneticRails {
                min_segment_length_mm,
                ..
            },
        ..
    } = &mut short_doc
        .mechanical
        .as_mut()
        .expect("magnetic rails mechanical")
        .architecture
    {
        // Larger than the 80 mm vertical edge, smaller than the 180 mm horizontal edge.
        *min_segment_length_mm = 90.0;
    }
    runtime.open_project(short_doc).unwrap();
    let scope = runtime.scope().unwrap();
    let accepted = runtime.model().accepted.unwrap();
    controller
        .enter_from_snapshot(&accepted, &scope, 1, None)
        .expect("enter rail session");

    let rails: Vec<_> = controller
        .candidates()
        .into_iter()
        .filter_map(|c| match c.item {
            PlacementItem::MagneticRail { rail } => Some(rail),
            _ => None,
        })
        .collect();
    let horiz = rails
        .iter()
        .find(|r| r.tangent.x.abs() > r.tangent.y.abs())
        .expect("horizontal rail");

    // Invalid rail length sets both rail_length_error and controller.error().
    let len_err = controller
        .set_rail_length(&horiz.id, 0.0)
        .expect_err("zero rail length fails");
    assert_eq!(controller.error().as_deref(), Some(len_err.as_str()));
    assert_eq!(
        controller.rail_length_error(&horiz.id).as_deref(),
        Some(len_err.as_str())
    );

    // Perpendicular rail nudge sets an edge-guidance error but still consumes the key.
    controller.select_item(Some(horiz.id.clone()));
    let before_perp = controller.candidate(&horiz.id).unwrap().item.at();
    assert!(controller.handle_keydown("ArrowUp", false, None, None, None));
    let nudge_err = controller.error().expect("perpendicular nudge error");
    assert!(nudge_err.contains("perimeter edge"), "{nudge_err}");
    assert_eq!(
        controller.candidate(&horiz.id).unwrap().item.at(),
        before_perp
    );

    // Along-edge nudge clears the prior error.
    assert!(controller.handle_keydown("ArrowRight", false, None, None, None));
    assert!(controller.error().is_none());

    // Add a short-run rail on a track segment shorter than min_segment + 2*wall and test fill_rail_run.
    let short_rail_id = horiz.id.clone();
    controller.with_session(|_| ()).unwrap();
    let short_track_id = "short-track";
    {
        let mut guard = controller.session.write();
        let session = guard.as_mut().unwrap();
        session.tracks.push(MechanicalGasketTrack {
            region_id: short_track_id.into(),
            start: Vec2 { x: 0.0, y: 0.0 },
            end: Vec2 { x: 40.0, y: 0.0 },
            start_anchor: 0.0,
            end_anchor: 1.0,
        });
        let mut short_rail = horiz.clone();
        short_rail.id = "short-rail".into();
        short_rail.region_id = short_track_id.into();
        short_rail.at = Vec2 { x: 20.0, y: 0.0 };
        short_rail.channel_center = Vec2 { x: 20.0, y: 2.6 };
        short_rail.length = 20.0;
        session
            .draft
            .place(PlacementItem::MagneticRail { rail: short_rail });
    }
    let short_err = controller
        .fill_rail_run("short-rail")
        .expect_err("short run fill_rail_run fails");
    assert!(short_err.contains("too short"), "{short_err}");
    assert_eq!(controller.error().as_deref(), Some(short_err.as_str()));
    assert_eq!(
        controller.rail_length_error("short-rail").as_deref(),
        Some(short_err.as_str())
    );

    // Blocked run fill_rail_run explains keepout/port/gasket obstruction.
    {
        let mut guard = controller.session.write();
        let session = guard.as_mut().unwrap();
        let mut blocker_rail = horiz.clone();
        blocker_rail.id = "blocker-rail".into();
        blocker_rail.length = 178.0;
        session
            .draft
            .place(PlacementItem::MagneticRail { rail: blocker_rail });
        session.re_evaluate();
    }
    // Insert an amber near obstacle and a self-fit MagneticFit obstacle ahead of the real blockers;
    // neither may be blamed as the run obstruction.
    {
        let mut guard = controller.session.write();
        let session = guard.as_mut().unwrap();
        if let Some(eval) = session
            .evaluations
            .iter_mut()
            .find(|eval| eval.item_id == short_rail_id)
        {
            eval.obstacles.insert(
                0,
                PlacementObstacle {
                    blocker_id: "rail-length".into(),
                    kind: PlacementObstacleKind::MagneticFit,
                    label: "SELF-FIT-LABEL-SHOULD-NOT-APPEAR".into(),
                    deficit_mm: 2.0,
                    near: false,
                    qualitative: false,
                    marker_pose: boardstudio_core_mechanical::mechanical::MarkerPose {
                        at: Vec2 { x: 0.0, y: 0.0 },
                        z: 0.0,
                    },
                },
            );
            eval.obstacles.insert(
                0,
                PlacementObstacle {
                    blocker_id: "near-only".into(),
                    kind: PlacementObstacleKind::Switch,
                    label: "NEAR-LABEL-SHOULD-NOT-APPEAR".into(),
                    deficit_mm: -0.2,
                    near: true,
                    qualitative: false,
                    marker_pose: boardstudio_core_mechanical::mechanical::MarkerPose {
                        at: Vec2 { x: 0.0, y: 0.0 },
                        z: 0.0,
                    },
                },
            );
        }
    }
    let blocked_err = controller
        .fill_rail_run(&short_rail_id)
        .expect_err("fully obstructed run fill_rail_run fails");
    assert!(blocked_err.contains("blocked by"), "{blocked_err}");
    assert!(
        !blocked_err.contains("NEAR-LABEL-SHOULD-NOT-APPEAR")
            && !blocked_err.contains("SELF-FIT-LABEL-SHOULD-NOT-APPEAR"),
        "{blocked_err}"
    );
    assert!(
        !blocked_err.contains("(ports, gaskets, or keepouts)"),
        "{blocked_err}"
    );
    assert_eq!(controller.error().as_deref(), Some(blocked_err.as_str()));
    assert_eq!(
        controller.rail_length_error(&short_rail_id).as_deref(),
        Some(blocked_err.as_str())
    );

    // 2. Discrete magnet snapping failure never places at an unsnapped coordinate.
    let mut mag_mech = default_mech_config("board");
    mag_mech.architecture = EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Plate,
        plate_mode: PlateMode::Plated,
        compression: boardstudio_model::model::GasketCompressionSpec::poron_default(),
        closure: CaseClosureSpec::Magnets {
            diameter_mm: 3.0,
            depth_mm: 2.1,
            step_height_mm: 3.0,
            radial_clearance_mm: 0.15,
            min_per_half: 4,
        },
        tuning: Default::default(),
        pad: Default::default(),
        two_piece: None,
    };
    // The mount pins a region id that does not exist, so no closure site
    // can accept it.
    let mut missing_region = ClosureMount::new(
        ClosureMountKind::Magnet,
        Mount {
            id: "magnet:missing-region:0".into(),
            at: Vec2 { x: 10.0, y: 10.0 },
            kind: MountKind::Hole,
            hole_diameter: 3.2,
            boss_diameter: None,
            height: None,
        },
    );
    missing_region.region_id = Some("missing-region".into());
    mag_mech.closure_mounts = Some(vec![missing_region]);
    let mag_doc = TestDoc::new("magnet-unsnapped-error")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 120.0, y: 80.0 })
        .with(|doc| doc.mechanical = Some(mag_mech))
        .build();
    let mag_rt = new_native_runtime();
    mag_rt.open_project(mag_doc).unwrap();
    let mag_scope = mag_rt.scope().unwrap();
    let mag_accepted = mag_rt.model().accepted.unwrap();
    controller
        .enter_from_snapshot(&mag_accepted, &mag_scope, 1, None)
        .expect("enter discrete magnet session");

    let mount_err = controller
        .set_mount_position(
            "magnet:missing-region:0",
            Collection::Closure,
            Vec2 { x: 55.0, y: 45.0 },
        )
        .expect_err("missing magnet region must reject unsnapped placement");
    assert!(mount_err.contains("eligible closure site"), "{mount_err}");
    assert_eq!(controller.error().as_deref(), Some(mount_err.as_str()));
    assert_eq!(
        controller
            .candidate("magnet:missing-region:0")
            .unwrap()
            .item
            .at(),
        Vec2 { x: 10.0, y: 10.0 }
    );

    let item_err = controller
        .set_item_position("magnet:missing-region:0", Vec2 { x: 55.0, y: 45.0 })
        .expect_err("set_item_position also rejects unsnapped magnet");
    assert_eq!(item_err, mount_err);

    // 3. Linked gasket mirror mismatch surfaces unlink message via set_item_position.
    {
        let mut guard = controller.session.write();
        let session = guard.as_mut().unwrap();
        session.tracks = vec![
            MechanicalGasketTrack {
                region_id: "g-left".into(),
                start: Vec2 { x: 0.0, y: 0.0 },
                end: Vec2 { x: 40.0, y: 0.0 },
                start_anchor: 0.0,
                end_anchor: 1.0,
            },
            MechanicalGasketTrack {
                region_id: "g-right".into(),
                start: Vec2 { x: 60.0, y: 0.0 },
                end: Vec2 { x: 80.0, y: 0.0 },
                start_anchor: 0.0,
                end_anchor: 1.0,
            },
        ];
        let left_support = MechanicalGasketSupport {
            id: "g-left:0".into(),
            region_id: "g-left".into(),
            outline_key: "outer".into(),
            at: Vec2 { x: 25.0, y: 0.0 },
            tangent: Vec2 { x: 1.0, y: 0.0 },
            normal: Vec2 { x: 0.0, y: 1.0 },
            anchor: 0.5,
            length: 20.0,
            width: 3.0,
            z: 0.0,
            thickness: 1.5,
            placement: None,
            fit_error: None,
            pair_id: Some("g-right:0".into()),
            mirror_axis: Some(50.0),
            unlinked: false,
        };
        let right_support = MechanicalGasketSupport {
            id: "g-right:0".into(),
            region_id: "g-right".into(),
            at: Vec2 { x: 75.0, y: 0.0 },
            pair_id: Some("g-left:0".into()),
            ..left_support.clone()
        };
        session.draft.place(PlacementItem::GasketSupport {
            support: left_support,
        });
        session.draft.place(PlacementItem::GasketSupport {
            support: right_support,
        });
    }
    let mirror_err = controller
        .set_item_position("g-left:0", Vec2 { x: 10.0, y: 0.0 })
        .expect_err("mirror track mismatch fails");
    assert!(mirror_err.contains("Mirrored partner"), "{mirror_err}");
    assert!(mirror_err.contains("unlink"), "{mirror_err}");
    assert_eq!(controller.error().as_deref(), Some(mirror_err.as_str()));
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn battery_slice_handles_and_floor_follow_sw9_and_restore_on_cancel() {
    use boardstudio_web_host::accepted_mechanical::preview_bodies_packet;
    use boardstudio_web_runtime::captured_case::publish_preview_packet;
    fn app() -> Element {
        let runtime = use_context::<Rc<Runtime>>();
        let controller = use_placement_draft_controller();
        use_context_provider(|| controller);
        let view = use_signal(TransientView::default);
        use_context_provider(|| view);
        let _ =
            crate::case_viewport::use_placement_mode_sync(&runtime.scope().unwrap(), view, None);
        rsx! {}
    }
    fn settle(dom: &mut VirtualDom) {
        for _ in 0..4 {
            crate::case_viewport::tests::run_queued_tasks(dom);
            dom.render_immediate_to_vec();
        }
    }
    let doc = TestDoc::new("sw9-placement")
        .board("board", &["sw9"])
        .part("sw9", 80., 30.)
        .rect_outline("board", Vec2 { x: 60., y: 30. }, Vec2 { x: 120., y: 60. })
        .with(|doc| {
            let mut config = default_mech_config("board");
            config.battery = battery_test_doc().mechanical.unwrap().battery;
            doc.mechanical = Some(config);
            let generator = serde_json::json!({
                "source": "ceoloide/switch_mx", "version": "1",
                "parameters": {"hotswap": true}
            });
            doc.definitions[0].generator = Some(serde_json::from_value(generator).unwrap());
        })
        .build();
    let runtime = new_native_runtime();
    runtime.open_project(doc).unwrap();
    let scope = runtime.scope().unwrap();
    let accepted = runtime.model().accepted.unwrap();
    let (assembly, _) = resolved_mechanical_cached(&accepted, &scope).unwrap();
    publish_preview_packet(
        &accepted,
        &scope,
        &preview_bodies_packet(&assembly).unwrap(),
    )
    .unwrap();
    let mut scene = runtime.case_fast_preview(&scope).unwrap();
    // Fast previews carry display meshes only. Picking uses the prepared bottom body.
    Rc::make_mut(&mut scene).prepared =
        Rc::new(boardstudio_core_kernel::case::prepare(&assembly.case).unwrap());
    let mut dom = VirtualDom::new(app);
    dom.provide_root_context(runtime.clone());
    dom.rebuild_to_vec();
    settle(&mut dom);
    let controller: PlacementDraftController = dom.runtime().consume_context(ScopeId::APP).unwrap();
    let view: Signal<TransientView> = dom.runtime().consume_context(ScopeId::APP).unwrap();
    let original = view();
    let pose = [5., 6., 30., 0., 0., 1., 1.];
    let (bridge, commands, _) = mock_bridge_with_pose(pose);
    controller
        .enter(&runtime, &scope, 2, Some(view), Some(&bridge), None)
        .unwrap();
    let cache = RefCell::default();
    let check = |top: f64, deep, blocked| {
        assert_eq!(view().section_z_mm, Some((top + 0.6) as f32));
        controller
            .with_session(|s| {
                let handles = crate::case_handles::project_placement_handles(
                    &scene,
                    &s.draft,
                    &s.evaluations,
                    &s.config,
                );
                assert_eq!(handles.len(), 2);
                assert!(
                    handles
                        .iter()
                        .all(|h| h.z == (top + 0.7) as f32 && h.invalid == blocked),
                    "{handles:?} {:?}",
                    s.evaluation_for("battery").unwrap().obstacles
                );
                let (frame, callout) =
                    crate::case_viewport::live_frame_for_session(&cache, s, Some("battery"), None);
                assert_eq!(
                    frame
                        .unwrap()
                        .proxies
                        .iter()
                        .any(|p| p.id == "live-proxy:battery-floor-guide"),
                    deep
                );
                if blocked {
                    assert!(callout.unwrap().red);
                } else if deep {
                    let hint = callout.unwrap();
                    assert!(!hint.red && hint.text.contains("SW9"), "{hint:?}");
                }
            })
            .unwrap();
    };
    settle(&mut dom);
    check(-1.6, false, false);
    controller.nudge_selected(40., 0.).unwrap();
    settle(&mut dom);
    // Socket underside at -3.6 mm plus the default 0.4 mm clearance.
    check(-4.0, true, false);
    controller.nudge_selected(-40., 0.).unwrap();
    settle(&mut dom);
    check(-1.6, false, false);
    controller.nudge_selected(-39., 0.).unwrap();
    settle(&mut dom);
    check(-1.6, false, true);
    controller.nudge_selected(79., 0.).unwrap();
    controller.cancel(Some(view), Some(&bridge), None);
    settle(&mut dom);
    assert_eq!(view(), original);
    assert_eq!(
        commands.borrow().last(),
        Some(&Viewport3dCommand::SetPose(pose))
    );
    assert!(!controller.is_active());

    controller
        .begin_instant(&accepted, &scope, "battery", Some(view), Some(&bridge))
        .unwrap();
    settle(&mut dom);
    let mut moved = controller
        .with_instant(|s| s.draft.battery().unwrap().clone())
        .unwrap();
    moved.at.x += 40.;
    moved.cable_exit.x += 40.;
    controller.set_battery(moved).unwrap();
    settle(&mut dom);
    assert_eq!(view().section_z_mm, Some(-3.4));
    controller.discard_instant(Some(view), Some(&bridge));
    settle(&mut dom);
    assert_eq!(view(), original);
}

fn centered_battery_doc() -> ProjectDoc {
    let mut doc = battery_test_doc();
    doc.outline = vec![boardstudio_model::model::OutlineFeature::Rect {
        id: "board-outline".into(),
        center: Vec2 { x: 50.0, y: 35.0 },
        size: Vec2 { x: 100.0, y: 70.0 },
        radius: 0.0,
        operation: boardstudio_model::model::Operation::Add,
        rotation: None,
        anchor_part_id: None,
    }];
    let mech = doc.mechanical.as_mut().unwrap();
    mech.mounts[0].at = Vec2 { x: 20.0, y: 20.0 };
    mech.mounts[1].at = Vec2 { x: 80.0, y: 50.0 };
    if let Some(closures) = mech.closure_mounts.as_mut() {
        closures[0].mount.at = Vec2 { x: 50.0, y: 62.0 };
    }
    if let Some(bat) = mech.battery.as_mut() {
        bat.at = Vec2 { x: 50.0, y: 35.0 };
        bat.cable_exit = Vec2 { x: 62.0, y: 35.0 };
    }
    doc
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn instant_battery_commit_rejects_blocked_and_incomplete_fit_while_restoring_view() {
    let runtime = new_native_runtime();
    runtime.open_project(centered_battery_doc()).unwrap();
    let scope = runtime.scope().unwrap();
    let accepted = runtime.model().accepted.unwrap();
    let initial_rev = accepted.document.revision;

    let (_dom, controller, mut view) = mount_controller_dom();
    view.set(TransientView {
        show_hidden: true,
        ..Default::default()
    });
    let original_view = *view.peek();
    let pose = [12.0, 8.0, 45.0, 0.0, 0.0, 1.0, 1.0];
    let (bridge, commands, _reg) = mock_bridge_with_pose(pose);

    // 1. Blocked instant drag onto mount m1 at (20, 20) rejects commit and restores view/camera.
    controller
        .begin_instant(&accepted, &scope, "battery", Some(view), Some(&bridge))
        .expect("begin instant drag");
    controller
        .set_item_position("battery", Vec2 { x: 20.0, y: 20.0 })
        .expect("stage blocked battery position");
    let blocked_err = controller
        .commit_instant(&runtime, Some(view), Some(&bridge))
        .expect_err("blocked battery instant commit must fail");
    assert!(
        blocked_err.contains("m1") || blocked_err.contains("blocks"),
        "{blocked_err}"
    );
    assert_eq!(
        runtime.model().accepted.as_ref().unwrap().document.revision,
        initial_rev
    );
    assert!(controller.with_instant(|_| ()).is_none());
    assert!(!controller.is_active());
    assert_eq!(*view.peek(), original_view);
    assert_eq!(
        commands.borrow().last(),
        Some(&Viewport3dCommand::SetPose(pose))
    );

    // 2. Incomplete battery fit (battery_fit == None) rejects commit and restores view/camera.
    controller
        .begin_instant(&accepted, &scope, "battery", Some(view), Some(&bridge))
        .expect("begin second instant drag");
    controller
        .set_item_position("battery", Vec2 { x: 52.0, y: 35.0 })
        .expect("stage shifted clear battery position");
    {
        let mut instant_slot = controller.instant;
        let mut guard = instant_slot.write();
        let session = guard.as_mut().unwrap();
        let eval = session
            .evaluations
            .iter_mut()
            .find(|e| e.item_id == "battery")
            .unwrap();
        eval.battery_fit = None;
    }
    let incomplete_err = controller
        .commit_instant(&runtime, Some(view), Some(&bridge))
        .expect_err("incomplete battery instant commit must fail");
    assert!(
        incomplete_err.contains("Checking fit") || incomplete_err.contains("incomplete"),
        "{incomplete_err}"
    );
    assert_eq!(
        runtime.model().accepted.as_ref().unwrap().document.revision,
        initial_rev
    );
    assert!(controller.with_instant(|_| ()).is_none());
    assert!(!controller.is_active());
    assert_eq!(*view.peek(), original_view);
    assert_eq!(
        commands.borrow().last(),
        Some(&Viewport3dCommand::SetPose(pose))
    );
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn deferred_apply_blocks_moved_blocked_or_incomplete_battery_but_allows_unrelated_mount_edit() {
    let runtime = new_native_runtime();
    runtime.open_project(centered_battery_doc()).unwrap();
    let scope = runtime.scope().unwrap();
    let initial_rev = runtime.model().accepted.as_ref().unwrap().document.revision;

    let (_dom, controller, view) = mount_controller_dom();
    let hole = boardstudio_web_runtime::test_support::block_on(
        crate::parts::load_mounting_hole_definition(),
    )
    .unwrap();
    controller.set_mounting_hole(Some(hole));
    let pose = [4.0, 5.0, 35.0, 0.0, 0.0, 1.0, 1.0];
    let (bridge, _commands, _reg) = mock_bridge_with_pose(pose);

    // Direct controller.apply() rejects a blocked or incomplete moved battery.
    controller
        .enter(&runtime, &scope, 2, Some(view), Some(&bridge), None)
        .expect("enter deferred session");
    controller
        .set_item_position("battery", Vec2 { x: 20.0, y: 20.0 })
        .expect("move battery onto mount m1");
    let blocked_err = controller
        .apply(&runtime, Some(view), Some(&bridge), None)
        .expect_err("direct apply must block conflicting battery move");
    assert!(
        blocked_err.contains("m1") || blocked_err.contains("blocks"),
        "{blocked_err}"
    );
    assert!(controller.is_active());
    assert_eq!(
        runtime.model().accepted.as_ref().unwrap().document.revision,
        initial_rev
    );
    controller
        .set_item_position("battery", Vec2 { x: 52.0, y: 35.0 })
        .expect("move battery to clear position before clearing battery_fit");
    {
        let mut session_slot = controller.session;
        let mut guard = session_slot.write();
        let session = guard.as_mut().unwrap();
        let eval = session
            .evaluations
            .iter_mut()
            .find(|e| e.item_id == "battery")
            .unwrap();
        eval.battery_fit = None;
    }
    let incomplete_err = controller
        .apply(&runtime, Some(view), Some(&bridge), None)
        .expect_err("direct apply must reject incomplete battery fit");
    assert!(
        incomplete_err.contains("Checking fit") || incomplete_err.contains("incomplete"),
        "{incomplete_err}"
    );
    assert!(controller.is_active());
    assert_eq!(
        runtime.model().accepted.as_ref().unwrap().document.revision,
        initial_rev
    );
    controller.cancel(Some(view), Some(&bridge), None);

    // Pre-existing blocked battery in saved doc must not block moving unrelated mount m2.
    let mut preblocked_doc = centered_battery_doc();
    preblocked_doc
        .mechanical
        .as_mut()
        .unwrap()
        .battery
        .as_mut()
        .unwrap()
        .at = Vec2 { x: 20.0, y: 20.0 };
    preblocked_doc
        .mechanical
        .as_mut()
        .unwrap()
        .battery
        .as_mut()
        .unwrap()
        .cable_exit = Vec2 { x: 32.0, y: 20.0 };
    runtime.open_project(preblocked_doc).unwrap();
    let scope = runtime.scope().unwrap();
    let preblocked_rev = runtime.model().accepted.as_ref().unwrap().document.revision;

    controller
        .enter(&runtime, &scope, 0, Some(view), Some(&bridge), None)
        .expect("enter mount placement");
    controller
        .set_mount_position("m2", Collection::Suspension, Vec2 { x: 75.0, y: 48.0 })
        .expect("move unrelated mount m2");
    let outcome = controller
        .apply(&runtime, Some(view), Some(&bridge), None)
        .expect("moving unrelated mount succeeds despite untouched blocked battery");
    assert!(matches!(outcome, PlacementApplyOutcome::Applied));
    assert_eq!(
        runtime.model().accepted.as_ref().unwrap().document.revision,
        preblocked_rev + 1
    );
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn focused_battery_callout_matches_shared_summary_and_is_not_preempted_by_unrelated_mount() {
    use crate::placement_types::BatteryPlacementSummary;
    use boardstudio_core_mechanical::mechanical::MarkerPose;
    use boardstudio_core_mechanical::mechanical::battery_fit::LimitingObstacle;
    use boardstudio_core_mechanical::mechanical::keepouts::KeepoutKind;

    let runtime = new_native_runtime();
    runtime.open_project(centered_battery_doc()).unwrap();
    let scope = runtime.scope().unwrap();
    let (_dom, controller, view) = mount_controller_dom();
    controller
        .enter(&runtime, &scope, 2, Some(view), None, None)
        .expect("enter battery session");

    {
        let mut session_slot = controller.session;
        let mut guard = session_slot.write();
        let session = guard.as_mut().unwrap();
        let accepted_height = session
            .evaluator
            .accepted_enclosure_height_mm()
            .expect("accepted enclosure height");
        session
            .part_references
            .insert("part-a".into(), "SW2".into());
        session
            .part_references
            .insert("part-b".into(), "SW9".into());

        // Inject an unrelated red obstacle on mount m1 so we confirm it cannot preempt battery callout.
        let m1_eval = session
            .evaluations
            .iter_mut()
            .find(|e| e.item_id == "m1")
            .unwrap();
        m1_eval.obstacles = vec![PlacementObstacle {
            blocker_id: "pcb".into(),
            kind: PlacementObstacleKind::Pcb,
            label: "PCB".into(),
            deficit_mm: 0.9,
            near: false,
            qualitative: false,
            marker_pose: MarkerPose {
                at: Vec2 { x: 20.0, y: 20.0 },
                z: 0.0,
            },
        }];

        let bat_eval = session
            .evaluations
            .iter_mut()
            .find(|e| e.item_id == "battery")
            .unwrap();
        bat_eval.obstacles.clear();
        let fit = bat_eval.battery_fit.as_mut().unwrap();
        fit.findings.clear();
        fit.enclosure_height_mm = accepted_height + 0.02;
        fit.limiting_obstacles = vec![
            LimitingObstacle {
                owner_id: "part-b".into(),
                kind: KeepoutKind::HotswapSocket,
                z_bottom_mm: -3.6,
            },
            LimitingObstacle {
                owner_id: "part-a".into(),
                kind: KeepoutKind::SwitchPin,
                z_bottom_mm: -3.6,
            },
        ];
    }

    let cache = RefCell::default();
    controller
        .with_session(|s| {
            let summary = BatteryPlacementSummary::project(
                &s.draft,
                &s.evaluations,
                s.evaluator.accepted_enclosure_height_mm(),
                &s.part_references,
                &s.config.architecture,
                s.stale.as_ref(),
            )
            .expect("battery summary");
            let (_frame, callout) =
                crate::case_viewport::live_frame_for_session(&cache, s, Some("battery"), None);
            let callout = callout.expect("focused battery callout");
            assert_eq!(callout.text, summary.status_label);
            assert!(!callout.red);
            assert!(
                callout.text.contains("SW2, SW9"),
                "expected sorted refs SW2, SW9 in {}",
                callout.text
            );
            assert!(
                callout.text.contains("+0.02 mm"),
                "expected 2-decimal precision in {}",
                callout.text
            );
            assert!(!callout.text.contains("PCB"), "{}", callout.text);
        })
        .unwrap();

    // Zero-delta / returned-to-accepted battery pose must not fall back to unrelated red mount m1.
    let zero_accepted = {
        let mut session_slot = controller.session;
        let mut guard = session_slot.write();
        let session = guard.as_mut().unwrap();
        let accepted_height = session
            .evaluator
            .accepted_enclosure_height_mm()
            .expect("accepted height");
        let bat_eval = session
            .evaluations
            .iter_mut()
            .find(|e| e.item_id == "battery")
            .unwrap();
        bat_eval.battery_fit.as_mut().unwrap().enclosure_height_mm = accepted_height;
        accepted_height
    };
    let _ = zero_accepted;
    controller
        .with_session(|s| {
            let (_frame, callout) =
                crate::case_viewport::live_frame_for_session(&cache, s, Some("battery"), None);
            assert!(
                callout.is_none(),
                "zero-delta focused battery fit must not leak unrelated mount callout: {callout:?}"
            );
        })
        .unwrap();
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn instant_split_mount_drag_validates_partner_battery_without_companion_half() {
    use boardstudio_core_mechanical::mechanical::{effective_inputs, features};
    use boardstudio_model::model::{
        MechanicalConstructionOwnership, MechanicalFeature, MechanicalFeatureKind,
        MechanicalFeatureMember, MechanicalFeatureState, MechanicalFeatureValue,
    };

    let mut left_mech = default_mech_config("board");
    let linked_m1 = Mount {
        id: "m1-left".into(),
        kind: MountKind::Boss,
        at: Vec2 { x: -25.0, y: 15.0 },
        hole_diameter: 2.2,
        boss_diameter: Some(4.5),
        height: Some(3.0),
    };
    let local_mount = Mount {
        id: "m-local-left".into(),
        kind: MountKind::Boss,
        at: Vec2 { x: 30.0, y: -15.0 },
        hole_diameter: 2.2,
        boss_diameter: Some(4.5),
        height: Some(3.0),
    };
    let right_linked_other = Mount {
        id: "m-local-right".into(),
        kind: MountKind::Boss,
        at: Vec2 { x: 25.0, y: -20.0 },
        hole_diameter: 2.2,
        boss_diameter: Some(4.5),
        height: Some(3.0),
    };
    let omitted_mount = Mount {
        id: "m-omitted-left".into(),
        kind: MountKind::Boss,
        at: Vec2 { x: -15.0, y: -25.0 },
        hole_diameter: 2.2,
        boss_diameter: Some(4.5),
        height: Some(3.0),
    };
    let plain_local_mount = Mount {
        id: "m-plain-local".into(),
        kind: MountKind::Boss,
        at: Vec2 { x: 30.0, y: 20.0 },
        hole_diameter: 2.2,
        boss_diameter: Some(4.5),
        height: Some(3.0),
    };
    left_mech.mounts = vec![local_mount, plain_local_mount];
    left_mech.closure_mounts = Some(Vec::new());
    left_mech.battery = Some(boardstudio_model::model::MechanicalBattery {
        preset: None,
        cable_width: Some(2.0),
        size: boardstudio_model::model::Vec3 {
            x: 12.0,
            y: 10.0,
            z: 3.0,
        },
        at: Vec2 { x: -20.0, y: -15.0 },
        cable_exit: Vec2 { x: -13.0, y: -15.0 },
        angle_deg: 0.0,
        recess_in_wedge: false,
        follow_underside: false,
        recess_in_floor: false,
        placement: boardstudio_model::model::BatteryPlacement::Manual,
    });

    let mut right_mech = left_mech.clone();
    right_mech.mounts = Vec::new();
    right_mech.battery = Some(boardstudio_model::model::MechanicalBattery {
        preset: None,
        cable_width: Some(2.0),
        size: boardstudio_model::model::Vec3 {
            x: 20.0,
            y: 12.0,
            z: 3.0,
        },
        at: Vec2 { x: -20.0, y: 10.0 },
        cable_exit: Vec2 { x: -9.0, y: 10.0 },
        angle_deg: 0.0,
        recess_in_wedge: false,
        follow_underside: false,
        recess_in_floor: false,
        placement: boardstudio_model::model::BatteryPlacement::Manual,
    });

    let construction = SharedEnclosureSpec::from_configuration(&left_mech);
    let mut doc = TestDoc::new("split-instant-partner-battery")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 80.0, y: 60.0 })
        .build();
    doc.mechanical = Some(left_mech.clone());
    doc.hardware = Some(HardwareConfiguration {
        instances: vec![
            PhysicalBoardInstance {
                id: "left".into(),
                name: "Left".into(),
                board_id: "board".into(),
                half: "left".into(),
                role: String::new(),
                flipped: false,
                controller_part_id: None,
                mechanical: Some(left_mech),
                mechanical_disabled: false,
                construction_ownership: MechanicalConstructionOwnership::Pair,
                mechanical_identity_reservation: None,
            },
            PhysicalBoardInstance {
                id: "right".into(),
                name: "Right".into(),
                board_id: "board".into(),
                half: "right".into(),
                role: String::new(),
                flipped: true,
                controller_part_id: None,
                mechanical: Some(right_mech),
                mechanical_disabled: false,
                construction_ownership: MechanicalConstructionOwnership::Pair,
                mechanical_identity_reservation: None,
            },
        ],
        pairs: vec![MechanicalMirrorPair {
            id: "pair".into(),
            members: ["left".into(), "right".into()],
            construction,
            mapping: boardstudio_model::model::Pose2 {
                at: Vec2 { x: 0.0, y: 0.0 },
                rotation: 0.0,
            },
            construction_source: "left".into(),
            halves: None,
            features: vec![
                MechanicalFeature {
                    id: "pair-m1".into(),
                    kind: MechanicalFeatureKind::Mount,
                    author: "left".into(),
                    value: MechanicalFeatureValue::Mount { mount: linked_m1 },
                    members: vec![
                        MechanicalFeatureMember {
                            instance_id: "left".into(),
                            feature_id: "m1-left".into(),
                            state: MechanicalFeatureState::Linked,
                        },
                        MechanicalFeatureMember {
                            instance_id: "right".into(),
                            feature_id: "m1-right".into(),
                            state: MechanicalFeatureState::Linked,
                        },
                    ],
                },
                MechanicalFeature {
                    id: "pair-local".into(),
                    kind: MechanicalFeatureKind::Mount,
                    author: "right".into(),
                    value: MechanicalFeatureValue::Mount {
                        mount: right_linked_other,
                    },
                    members: vec![
                        MechanicalFeatureMember {
                            instance_id: "left".into(),
                            feature_id: "m-local-left".into(),
                            state: MechanicalFeatureState::Local,
                        },
                        MechanicalFeatureMember {
                            instance_id: "right".into(),
                            feature_id: "m-local-right".into(),
                            state: MechanicalFeatureState::Linked,
                        },
                    ],
                },
                MechanicalFeature {
                    id: "pair-omitted".into(),
                    kind: MechanicalFeatureKind::Mount,
                    author: "left".into(),
                    value: MechanicalFeatureValue::Mount {
                        mount: omitted_mount,
                    },
                    members: vec![
                        MechanicalFeatureMember {
                            instance_id: "left".into(),
                            feature_id: "m-omitted-left".into(),
                            state: MechanicalFeatureState::Linked,
                        },
                        MechanicalFeatureMember {
                            instance_id: "right".into(),
                            feature_id: "m-omitted-right".into(),
                            state: MechanicalFeatureState::Omitted,
                        },
                    ],
                },
            ],
        }],
        ..Default::default()
    });
    features::validate(&doc).expect("valid split pair fixture");

    let runtime = new_native_runtime();
    runtime.open_project(doc).unwrap();
    let left_scope = Scope {
        instance_id: Some("left".into()),
        ..runtime.scope().unwrap()
    };
    let accepted = runtime.model().accepted.unwrap();
    let initial_rev = accepted.document.revision;

    let (_dom, controller, view) = mount_controller_dom();
    let hole = boardstudio_web_runtime::test_support::block_on(
        crate::parts::load_mounting_hole_definition(),
    )
    .unwrap();
    controller.set_mounting_hole(Some(hole));

    // Move linked mount m1-left to (20, 10): clear on left half ([-40..40, -30..30]), overlaps
    // partner battery (-20, 10) on right half as m1-right.
    controller
        .begin_instant(&accepted, &left_scope, "m1-left", Some(view), None)
        .expect("begin instant drag on mirrored split");
    assert_eq!(
        controller.with_instant(|s| s.has_companion_half()),
        Some(false),
        "instant drag must keep companion rendering disabled"
    );
    controller
        .set_item_position("m1-left", Vec2 { x: 20.0, y: 10.0 })
        .expect("stage partner-conflicting mount pose");
    controller
        .with_instant(|s| {
            let eval = s.evaluation_for("m1-left").expect("m1-left evaluation");
            assert!(
                eval.obstacles.iter().any(|o| !o.near
                    && o.kind == PlacementObstacleKind::Battery
                    && o.label.starts_with("Partner half · ")),
                "expected partner battery blocker on instant drag, got {:?}",
                eval.obstacles
            );
            assert!(
                s.commit_block_reason().is_some(),
                "partner battery overlap must block commit eligibility"
            );
        })
        .unwrap();
    let blocked_err = controller
        .commit_instant(&runtime, Some(view), None)
        .expect_err("instant release must block partner-only battery overlap");
    assert!(!blocked_err.is_empty());
    assert_eq!(
        runtime.model().accepted.as_ref().unwrap().document.revision,
        initial_rev
    );
    assert!(controller.with_instant(|_| ()).is_none());

    // Drag m1-left to (20, -15), clear on both halves -> commit succeeds cleanly with +1 revision,
    // and right's linked counterpart m1-right moves to (-20, -15).
    controller
        .begin_instant(&accepted, &left_scope, "m1-left", Some(view), None)
        .expect("begin second instant drag");
    controller
        .set_item_position("m1-left", Vec2 { x: 20.0, y: -15.0 })
        .expect("stage clear mount pose on both halves");
    assert_eq!(
        controller
            .with_instant(|s| s.commit_block_reason())
            .flatten(),
        None
    );
    let outcome = controller
        .commit_instant(&runtime, Some(view), None)
        .expect("clear pose on both halves commits");
    assert!(matches!(outcome, PlacementApplyOutcome::Applied));
    let mut current_accepted = runtime.model().accepted.unwrap();
    assert_eq!(current_accepted.document.revision, initial_rev + 1);
    let right_target =
        boardstudio_core_mechanical::mechanical::change::MechanicalTarget::Instance {
            instance_id: "right".into(),
        };
    let right_inputs = effective_inputs(&current_accepted.document, &[], &right_target)
        .expect("effective inputs for right half");
    let right_counterpart = right_inputs
        .configuration
        .mounts
        .iter()
        .find(|m| m.id == "m1-right")
        .expect("linked counterpart m1-right on right half");
    assert!((right_counterpart.at.x - (-20.0)).abs() < 1e-6);
    assert!((right_counterpart.at.y - (-15.0)).abs() < 1e-6);

    // Valid negative controls (Local/Linked, Linked/Omitted, and plain local mount without a pair
    // record): each moves onto an XY whose mirror hits right's battery yet commits cleanly without
    // partner blocking or altering right's mounts.
    for (idx, (item_id, target_at)) in [
        ("m-local-left", Vec2 { x: 20.0, y: 4.5 }),
        ("m-omitted-left", Vec2 { x: 20.0, y: 10.5 }),
        ("m-plain-local", Vec2 { x: 20.0, y: 16.0 }),
    ]
    .into_iter()
    .enumerate()
    {
        controller
            .begin_instant(&current_accepted, &left_scope, item_id, Some(view), None)
            .expect("begin negative-control mount instant drag");
        controller
            .set_item_position(item_id, target_at)
            .expect("stage negative-control mount pose");
        controller
            .with_instant(|s| {
                let eval = s.evaluation_for(item_id).expect("evaluation");
                assert!(eval.mirrored.is_none(), "{item_id} must not mirror");
                assert!(eval.is_clear(), "{item_id} obstacles: {:?}", eval.obstacles);
                assert_eq!(s.commit_block_reason(), None);
            })
            .unwrap();
        let outcome = controller
            .commit_instant(&runtime, Some(view), None)
            .expect("unlinked/local control commits cleanly");
        assert!(matches!(outcome, PlacementApplyOutcome::Applied));
        current_accepted = runtime.model().accepted.unwrap();
        assert_eq!(
            current_accepted.document.revision,
            initial_rev + 2 + idx as u64
        );
        let right_after = effective_inputs(&current_accepted.document, &[], &right_target)
            .expect("effective inputs for right half after unlinked edit");
        let right_m1 = right_after
            .configuration
            .mounts
            .iter()
            .find(|m| m.id == "m1-right")
            .unwrap();
        assert!((right_m1.at.x - (-20.0)).abs() < 1e-6);
        assert!((right_m1.at.y - (-15.0)).abs() < 1e-6);
        assert!(
            !right_after
                .configuration
                .mounts
                .iter()
                .any(|m| m.id == "m-omitted-right" || m.id == "m-plain-local")
        );
    }
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn missing_partner_clearance_blocks_linked_edits_and_allows_local_edits() {
    use crate::mechanical_settings::{PlacementView, use_placement_view_provider};
    use boardstudio_core_mechanical::mechanical::features;
    use boardstudio_model::model::{
        MechanicalConstructionOwnership, MechanicalFeature, MechanicalFeatureKind,
        MechanicalFeatureMember, MechanicalFeatureState, MechanicalFeatureValue,
    };

    let mut left_mech = default_mech_config("board");
    let linked_m1 = Mount {
        id: "m1-left".into(),
        kind: MountKind::Boss,
        at: Vec2 { x: -25.0, y: 15.0 },
        hole_diameter: 2.2,
        boss_diameter: Some(4.5),
        height: Some(3.0),
    };
    let local_mount = Mount {
        id: "m-local-left".into(),
        kind: MountKind::Boss,
        at: Vec2 { x: 25.0, y: -15.0 },
        hole_diameter: 2.2,
        boss_diameter: Some(4.5),
        height: Some(3.0),
    };
    let right_linked_other = Mount {
        id: "m-local-right".into(),
        kind: MountKind::Boss,
        at: Vec2 { x: -25.0, y: -15.0 },
        hole_diameter: 2.2,
        boss_diameter: Some(4.5),
        height: Some(3.0),
    };
    let omitted_mount = Mount {
        id: "m-omitted-left".into(),
        kind: MountKind::Boss,
        at: Vec2 { x: -15.0, y: -25.0 },
        hole_diameter: 2.2,
        boss_diameter: Some(4.5),
        height: Some(3.0),
    };
    let plain_local_mount = Mount {
        id: "m-plain-local".into(),
        kind: MountKind::Boss,
        at: Vec2 { x: 30.0, y: 20.0 },
        hole_diameter: 2.2,
        boss_diameter: Some(4.5),
        height: Some(3.0),
    };
    left_mech.mounts = vec![local_mount, plain_local_mount];
    left_mech.closure_mounts = Some(Vec::new());
    let construction = SharedEnclosureSpec::from_configuration(&left_mech);
    let mut right_mech = left_mech.clone();
    right_mech.board_id = "board-right".into();
    right_mech.mounts = vec![Mount {
        id: "invalid-partner-mount".into(),
        kind: MountKind::Hole,
        at: Vec2 { x: 999.0, y: 999.0 },
        hole_diameter: 0.0,
        boss_diameter: None,
        height: None,
    }];

    let mut doc = TestDoc::new("split-missing-partner-clearance")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 80.0, y: 60.0 })
        .board("board-right", &[])
        .rect_outline("board-right", Vec2::default(), Vec2 { x: 80.0, y: 60.0 })
        .build();
    doc.mechanical = Some(left_mech.clone());
    doc.hardware = Some(HardwareConfiguration {
        instances: vec![
            PhysicalBoardInstance {
                id: "left".into(),
                name: "Left".into(),
                board_id: "board".into(),
                half: "left".into(),
                role: String::new(),
                flipped: false,
                controller_part_id: None,
                mechanical: Some(left_mech),
                mechanical_disabled: false,
                construction_ownership: MechanicalConstructionOwnership::Pair,
                mechanical_identity_reservation: None,
            },
            PhysicalBoardInstance {
                id: "right".into(),
                name: "Right".into(),
                board_id: "board-right".into(),
                half: "right".into(),
                role: String::new(),
                flipped: true,
                controller_part_id: None,
                mechanical: Some(right_mech),
                mechanical_disabled: false,
                construction_ownership: MechanicalConstructionOwnership::Pair,
                mechanical_identity_reservation: None,
            },
        ],
        pairs: vec![MechanicalMirrorPair {
            id: "pair".into(),
            members: ["left".into(), "right".into()],
            construction,
            mapping: boardstudio_model::model::Pose2 {
                at: Vec2 { x: 0.0, y: 0.0 },
                rotation: 0.0,
            },
            construction_source: "left".into(),
            halves: None,
            features: vec![
                MechanicalFeature {
                    id: "pair-m1".into(),
                    kind: MechanicalFeatureKind::Mount,
                    author: "left".into(),
                    value: MechanicalFeatureValue::Mount { mount: linked_m1 },
                    members: vec![
                        MechanicalFeatureMember {
                            instance_id: "left".into(),
                            feature_id: "m1-left".into(),
                            state: MechanicalFeatureState::Linked,
                        },
                        MechanicalFeatureMember {
                            instance_id: "right".into(),
                            feature_id: "m1-right".into(),
                            state: MechanicalFeatureState::Linked,
                        },
                    ],
                },
                MechanicalFeature {
                    id: "pair-local".into(),
                    kind: MechanicalFeatureKind::Mount,
                    author: "right".into(),
                    value: MechanicalFeatureValue::Mount {
                        mount: right_linked_other,
                    },
                    members: vec![
                        MechanicalFeatureMember {
                            instance_id: "left".into(),
                            feature_id: "m-local-left".into(),
                            state: MechanicalFeatureState::Local,
                        },
                        MechanicalFeatureMember {
                            instance_id: "right".into(),
                            feature_id: "m-local-right".into(),
                            state: MechanicalFeatureState::Linked,
                        },
                    ],
                },
                MechanicalFeature {
                    id: "pair-omitted".into(),
                    kind: MechanicalFeatureKind::Mount,
                    author: "left".into(),
                    value: MechanicalFeatureValue::Mount {
                        mount: omitted_mount,
                    },
                    members: vec![
                        MechanicalFeatureMember {
                            instance_id: "left".into(),
                            feature_id: "m-omitted-left".into(),
                            state: MechanicalFeatureState::Linked,
                        },
                        MechanicalFeatureMember {
                            instance_id: "right".into(),
                            feature_id: "m-omitted-right".into(),
                            state: MechanicalFeatureState::Omitted,
                        },
                    ],
                },
            ],
        }],
        ..Default::default()
    });
    features::validate(&doc).expect("valid split pair fixture");

    let runtime = new_native_runtime();
    runtime.open_project(doc).unwrap();
    let left_scope = Scope {
        instance_id: Some("left".into()),
        ..runtime.scope().unwrap()
    };
    let accepted = runtime.model().accepted.unwrap();
    let initial_rev = accepted.document.revision;

    fn app_with_placement_view() -> Element {
        let controller = use_placement_draft_controller();
        let transient = use_signal(TransientView::default);
        use_context_provider(|| controller);
        use_context_provider(|| transient);
        use_placement_view_provider(controller);
        rsx! {}
    }
    let mut dom = VirtualDom::new(app_with_placement_view);
    dom.rebuild_to_vec();
    let controller: PlacementDraftController = dom.runtime().consume_context(ScopeId::APP).unwrap();
    let view: Signal<TransientView> = dom.runtime().consume_context(ScopeId::APP).unwrap();
    let placement_view: PlacementView = dom.runtime().consume_context(ScopeId::APP).unwrap();
    let hole = boardstudio_web_runtime::test_support::block_on(
        crate::parts::load_mounting_hole_definition(),
    )
    .unwrap();
    controller.set_mounting_hole(Some(hole));

    // 1. Instant drag on linked mount m1-left must block when partner clearance fails.
    controller
        .begin_instant(&accepted, &left_scope, "m1-left", Some(view), None)
        .expect("begin instant drag for linked mount");
    controller
        .set_item_position("m1-left", Vec2 { x: -20.0, y: 15.0 })
        .expect("stage linked mount move");
    controller
        .with_instant(|s| {
            assert!(s.evaluator.partner_validation_error().is_some());
            let eval = s.evaluation_for("m1-left").expect("m1-left evaluation");
            assert!(eval.mirrored.is_none());
            assert!(eval.obstacles.iter().any(|o| !o.near
                && o.qualitative
                && o.blocker_id == "partner-clearance-unavailable"));
            assert!(s.commit_block_reason().is_some());
        })
        .unwrap();
    let instant_err = controller
        .commit_instant(&runtime, Some(view), None)
        .expect_err("linked instant commit must block without partner clearance");
    assert!(instant_err.contains("Partner half"), "{instant_err}");
    assert_eq!(
        runtime.model().accepted.as_ref().unwrap().document.revision,
        initial_rev
    );

    // 2. Instant drags on Local/Linked, Linked/Omitted, and plain local mount stay unblocked.
    let mut current_accepted = accepted;
    for (idx, (item_id, target_at)) in [
        ("m-local-left", Vec2 { x: 20.0, y: -15.0 }),
        ("m-omitted-left", Vec2 { x: -10.0, y: -25.0 }),
        ("m-plain-local", Vec2 { x: 25.0, y: 20.0 }),
    ]
    .into_iter()
    .enumerate()
    {
        controller
            .begin_instant(&current_accepted, &left_scope, item_id, Some(view), None)
            .expect("begin instant drag for local/omitted mount");
        controller
            .set_item_position(item_id, target_at)
            .expect("stage local/omitted mount move");
        controller
            .with_instant(|s| {
                let eval = s.evaluation_for(item_id).expect("evaluation");
                assert!(eval.is_clear(), "{item_id} obstacles: {:?}", eval.obstacles);
                assert_eq!(s.commit_block_reason(), None);
            })
            .unwrap();
        let outcome = controller
            .commit_instant(&runtime, Some(view), None)
            .expect("local/omitted instant commit succeeds without partner clearance");
        assert!(matches!(outcome, PlacementApplyOutcome::Applied));
        current_accepted = runtime.model().accepted.unwrap();
        assert_eq!(
            current_accepted.document.revision,
            initial_rev + 1 + idx as u64
        );
    }

    // 3. Deferred Apply: moving linked m1-left blocks both UI `can_apply()` and `apply()`, while
    // moving only local m-plain-local keeps `can_apply() == true` and applies cleanly.
    controller
        .enter_from_snapshot(&current_accepted, &left_scope, 1, None)
        .expect("open deferred placement session");
    controller
        .set_item_position("m1-left", Vec2 { x: -18.0, y: 15.0 })
        .expect("stage linked move in deferred session");
    dom.render_immediate_to_vec();
    controller
        .with_session(|s| {
            assert!(s.commit_block_reason().is_some());
        })
        .unwrap();
    assert!(
        !placement_view
            .read()
            .as_ref()
            .expect("placement view")
            .can_apply(),
        "can_apply must be false when touched linked item lacks partner clearance"
    );
    let deferred_err = controller
        .apply(&runtime, Some(view), None, None)
        .expect_err("deferred Apply must reject linked edit when partner clearance is unavailable");
    assert!(deferred_err.contains("Partner half"), "{deferred_err}");
    assert_eq!(
        runtime.model().accepted.as_ref().unwrap().document.revision,
        initial_rev + 3
    );

    controller.cancel(Some(view), None, None);
    controller
        .enter_from_snapshot(&current_accepted, &left_scope, 1, None)
        .expect("reopen clean deferred placement session");
    controller
        .set_item_position("m-plain-local", Vec2 { x: 18.0, y: 20.0 })
        .expect("stage ordinary local move in deferred session");
    dom.render_immediate_to_vec();
    controller
        .with_session(|s| {
            assert_eq!(s.commit_block_reason(), None);
        })
        .unwrap();
    let view_snapshot = placement_view.read();
    let local_view = view_snapshot.as_ref().expect("local placement view");
    assert!(
        local_view.can_apply(),
        "can_apply must allow ordinary local edit even when linked item lacks partner clearance: {:?}",
        local_view.blockers
    );
    drop(view_snapshot);
    let deferred_ok = controller
        .apply(&runtime, Some(view), None, None)
        .expect("deferred Apply allows ordinary local edit");
    assert!(matches!(deferred_ok, PlacementApplyOutcome::Applied));
    assert_eq!(
        runtime.model().accepted.as_ref().unwrap().document.revision,
        initial_rev + 4
    );
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn asymmetric_split_removal_only_unauthored_closure_blocks_apply_and_can_apply() {
    use crate::mechanical_settings::{PlacementView, use_placement_view_provider};
    use crate::placement_types::PlacementDiffSummary;
    use boardstudio_core_mechanical::mechanical::features;
    use boardstudio_model::model::MechanicalConstructionOwnership;

    let mut left_mech = default_mech_config("board");
    left_mech.architecture = EnclosureArchitecture::Rigid {
        integrated_plate_frame: false,
        bottom_style: boardstudio_model::model::MechanicalBottomStyle::Shell,
        middle_frame: false,
    };
    left_mech.wall_thickness = 10.0;
    left_mech.closure_mounts = None;
    left_mech.battery = Some(boardstudio_model::model::MechanicalBattery {
        preset: None,
        cable_width: Some(2.0),
        size: boardstudio_model::model::Vec3 {
            x: 24.0,
            y: 12.0,
            z: 6.0,
        },
        at: Vec2 { x: 15.0, y: 0.0 },
        cable_exit: Vec2 { x: 29.0, y: 0.0 },
        angle_deg: 0.0,
        recess_in_wedge: false,
        follow_underside: false,
        recess_in_floor: false,
        placement: boardstudio_model::model::BatteryPlacement::Manual,
    });
    let mut right_mech = left_mech.clone();
    right_mech.battery = Some(boardstudio_model::model::MechanicalBattery {
        preset: None,
        cable_width: Some(2.0),
        size: boardstudio_model::model::Vec3 {
            x: 24.0,
            y: 12.0,
            z: 10.0,
        },
        at: Vec2 { x: 40.0, y: 0.0 },
        cable_exit: Vec2 { x: 54.0, y: 0.0 },
        angle_deg: 0.0,
        recess_in_wedge: false,
        follow_underside: false,
        recess_in_floor: false,
        placement: boardstudio_model::model::BatteryPlacement::Manual,
    });

    let construction = SharedEnclosureSpec::from_configuration(&left_mech);
    let mut doc = TestDoc::new("split-removal-only-closure")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 140.0, y: 70.0 })
        .build();
    doc.mechanical = Some(left_mech.clone());
    doc.hardware = Some(HardwareConfiguration {
        instances: vec![
            PhysicalBoardInstance {
                id: "left".into(),
                name: "Left".into(),
                board_id: "board".into(),
                half: "left".into(),
                role: String::new(),
                flipped: false,
                controller_part_id: None,
                mechanical: Some(left_mech),
                mechanical_disabled: false,
                construction_ownership: MechanicalConstructionOwnership::Pair,
                mechanical_identity_reservation: None,
            },
            PhysicalBoardInstance {
                id: "right".into(),
                name: "Right".into(),
                board_id: "board".into(),
                half: "right".into(),
                role: String::new(),
                flipped: true,
                controller_part_id: None,
                mechanical: Some(right_mech),
                mechanical_disabled: false,
                construction_ownership: MechanicalConstructionOwnership::Pair,
                mechanical_identity_reservation: None,
            },
        ],
        pairs: vec![MechanicalMirrorPair {
            id: "pair".into(),
            members: ["left".into(), "right".into()],
            construction,
            mapping: boardstudio_model::model::Pose2 {
                at: Vec2 { x: 0.0, y: 0.0 },
                rotation: 0.0,
            },
            construction_source: "left".into(),
            halves: None,
            features: vec![],
        }],
        ..Default::default()
    });
    features::validate(&doc).expect("valid split closure fixture");

    let runtime = new_native_runtime();
    runtime.open_project(doc).unwrap();
    let left_scope = Scope {
        instance_id: Some("left".into()),
        ..runtime.scope().unwrap()
    };
    let accepted = runtime.model().accepted.unwrap();
    let initial_rev = accepted.document.revision;

    fn app_with_placement_view() -> Element {
        let controller = use_placement_draft_controller();
        let transient = use_signal(TransientView::default);
        use_context_provider(|| controller);
        use_context_provider(|| transient);
        use_placement_view_provider(controller);
        rsx! {}
    }
    let mut dom = VirtualDom::new(app_with_placement_view);
    dom.rebuild_to_vec();
    let controller: PlacementDraftController = dom.runtime().consume_context(ScopeId::APP).unwrap();
    let view: Signal<TransientView> = dom.runtime().consume_context(ScopeId::APP).unwrap();
    let placement_view: PlacementView = dom.runtime().consume_context(ScopeId::APP).unwrap();
    let hole = boardstudio_web_runtime::test_support::block_on(
        crate::parts::load_mounting_hole_definition(),
    )
    .unwrap();
    controller.set_mounting_hole(Some(hole));

    controller
        .enter_from_snapshot(&accepted, &left_scope, 1, None)
        .expect("enter deferred placement session");
    let closure_id = controller
        .with_session(|s| {
            s.draft
                .candidates
                .iter()
                .find_map(|c| match &c.item {
                    PlacementItem::Mount {
                        mount,
                        collection: boardstudio_core_mechanical::mechanical::change::MountCollection::Closure,
                    } => Some(mount.id.clone()),
                    _ => None,
                })
                .expect("seeded unauthored closure")
        })
        .unwrap();
    {
        let mut slot = controller.session;
        let mut guard = slot.write();
        let session = guard.as_mut().unwrap();
        assert!(session.draft.remove(&closure_id));
        session.re_evaluate();
    }
    dom.render_immediate_to_vec();
    controller
        .with_session(|s| {
            let diff = PlacementDiffSummary::between(&s.base_draft, &s.draft);
            assert!(diff.added.is_empty());
            assert!(diff.moved.is_empty());
            assert_eq!(diff.removed, vec![closure_id.clone()]);
            assert!(!diff.materialized.is_empty());
            let reason = s
                .commit_block_reason()
                .expect("removal-only materialization must block commit");
            assert!(reason.contains("Partner half"), "{reason}");
        })
        .unwrap();
    assert!(
        !placement_view
            .read()
            .as_ref()
            .expect("placement view")
            .can_apply(),
        "can_apply must be false for removal-only asymmetric unauthored closure materialization"
    );
    let err = controller
        .apply(&runtime, Some(view), None, None)
        .expect_err("deferred apply must reject removal-only asymmetric closure materialization");
    assert!(err.contains("Partner half"), "{err}");
    assert_eq!(
        runtime.model().accepted.as_ref().unwrap().document.revision,
        initial_rev
    );
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn missing_partner_clearance_blocks_linked_rail_pin_and_remove_in_deferred_session() {
    use crate::mechanical_settings::{PlacementView, use_placement_view_provider};
    use boardstudio_core_mechanical::mechanical::features;
    use boardstudio_model::model::{
        GasketCarrier, GasketCompressionSpec, GasketPlacement, GasketStyle,
        MechanicalConstructionOwnership, MechanicalFeature, MechanicalFeatureKind,
        MechanicalFeatureMember, MechanicalFeatureState, MechanicalFeatureValue, PlateMode,
    };

    let mut left_mech = default_mech_config("board");
    left_mech.architecture = EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Pcb,
        plate_mode: PlateMode::Plated,
        compression: GasketCompressionSpec::poron_default(),
        closure: CaseClosureSpec::default_magnetic_rails(),
        tuning: Default::default(),
        pad: Default::default(),
        two_piece: None,
    };
    let baseline_doc = TestDoc::new("split-rail-partner-baseline")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 100.0, y: 70.0 })
        .with(|d| d.mechanical = Some(left_mech.clone()))
        .build();
    let baseline_rt = new_native_runtime();
    baseline_rt.open_project(baseline_doc).unwrap();
    let baseline_accepted = baseline_rt.model().accepted.unwrap();
    let baseline_scope = baseline_rt.scope().unwrap();
    let (baseline_asm, _) = resolved_mechanical_cached(&baseline_accepted, &baseline_scope)
        .expect("baseline magnetic rails resolve");
    let seed_rail = &baseline_asm.magnetic_rails[0];
    let existing_rail_id = "rail-existing".to_owned();
    let existing_rail_anchor = MagneticRailAnchor {
        id: existing_rail_id.clone(),
        region_id: seed_rail.region_id.clone(),
        outline_key: seed_rail.outline_key.clone(),
        anchor: seed_rail.anchor,
        length: Some(seed_rail.length),
        placement: Some(GasketPlacement::User),
        unlinked: false,
        suppressed: false,
    };

    let construction = SharedEnclosureSpec::from_configuration(&left_mech);
    let mut right_mech = left_mech.clone();
    right_mech.board_id = "board-right".into();
    right_mech.mounts = vec![Mount {
        id: "invalid-partner-mount".into(),
        kind: MountKind::Hole,
        at: Vec2 { x: 999.0, y: 999.0 },
        hole_diameter: 0.0,
        boss_diameter: None,
        height: None,
    }];
    let mut doc = TestDoc::new("split-rail-partner-missing")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 100.0, y: 70.0 })
        .board("board-right", &[])
        .rect_outline("board-right", Vec2::default(), Vec2 { x: 100.0, y: 70.0 })
        .build();
    doc.mechanical = Some(left_mech.clone());
    doc.hardware = Some(HardwareConfiguration {
        instances: vec![
            PhysicalBoardInstance {
                id: "left".into(),
                name: "Left".into(),
                board_id: "board".into(),
                half: "left".into(),
                role: String::new(),
                flipped: false,
                controller_part_id: None,
                mechanical: Some(left_mech),
                mechanical_disabled: false,
                construction_ownership: MechanicalConstructionOwnership::Pair,
                mechanical_identity_reservation: None,
            },
            PhysicalBoardInstance {
                id: "right".into(),
                name: "Right".into(),
                board_id: "board-right".into(),
                half: "right".into(),
                role: String::new(),
                flipped: true,
                controller_part_id: None,
                mechanical: Some(right_mech),
                mechanical_disabled: false,
                construction_ownership: MechanicalConstructionOwnership::Pair,
                mechanical_identity_reservation: None,
            },
        ],
        pairs: vec![MechanicalMirrorPair {
            id: "pair".into(),
            members: ["left".into(), "right".into()],
            construction,
            mapping: boardstudio_model::model::Pose2 {
                at: Vec2 { x: 0.0, y: 0.0 },
                rotation: 0.0,
            },
            construction_source: "left".into(),
            halves: None,
            features: vec![MechanicalFeature {
                id: "pair-rail-existing".into(),
                kind: MechanicalFeatureKind::MagneticRail,
                author: "left".into(),
                value: MechanicalFeatureValue::MagneticRail {
                    rail: existing_rail_anchor,
                },
                members: vec![
                    MechanicalFeatureMember {
                        instance_id: "left".into(),
                        feature_id: existing_rail_id.clone(),
                        state: MechanicalFeatureState::Linked,
                    },
                    MechanicalFeatureMember {
                        instance_id: "right".into(),
                        feature_id: "rail-existing-right".into(),
                        state: MechanicalFeatureState::Linked,
                    },
                ],
            }],
        }],
        ..Default::default()
    });
    features::validate(&doc).expect("valid split magnetic-rail fixture");

    let runtime = new_native_runtime();
    runtime.open_project(doc).unwrap();
    let left_scope = Scope {
        instance_id: Some("left".into()),
        ..runtime.scope().unwrap()
    };
    let accepted = runtime.model().accepted.unwrap();
    let initial_rev = accepted.document.revision;

    fn app_with_placement_view() -> Element {
        let controller = use_placement_draft_controller();
        let transient = use_signal(TransientView::default);
        use_context_provider(|| controller);
        use_context_provider(|| transient);
        use_placement_view_provider(controller);
        rsx! {}
    }
    let mut dom = VirtualDom::new(app_with_placement_view);
    dom.rebuild_to_vec();
    let controller: PlacementDraftController = dom.runtime().consume_context(ScopeId::APP).unwrap();
    let view: Signal<TransientView> = dom.runtime().consume_context(ScopeId::APP).unwrap();
    let placement_view: PlacementView = dom.runtime().consume_context(ScopeId::APP).unwrap();
    let hole = boardstudio_web_runtime::test_support::block_on(
        crate::parts::load_mounting_hole_definition(),
    )
    .unwrap();
    controller.set_mounting_hole(Some(hole));

    // 1. Pin-only change on linked magnetic rail blocks Apply + can_apply when partner clearance is unavailable.
    controller
        .enter_from_snapshot(&accepted, &left_scope, 1, None)
        .expect("enter deferred rail session");
    let rail_id = controller
        .with_session(|s| {
            s.draft
                .candidates
                .iter()
                .find_map(|c| match &c.item {
                    PlacementItem::MagneticRail { rail } if !c.pinned => Some(rail.id.clone()),
                    _ => None,
                })
                .expect("seeded unpinned magnetic rail")
        })
        .unwrap();
    assert!(controller.toggle_pin(&rail_id));
    dom.render_immediate_to_vec();
    controller
        .with_session(|s| {
            assert!(s.evaluator.partner_validation_error().is_some());
            let reason = s
                .commit_block_reason()
                .expect("pin-only linked rail edit must block without partner clearance");
            assert!(reason.contains("Partner half"), "{reason}");
        })
        .unwrap();
    assert!(
        !placement_view
            .read()
            .as_ref()
            .expect("placement view")
            .can_apply(),
        "can_apply must be false for pin-only linked rail edit when partner clearance is unavailable"
    );
    let pin_err = controller
        .apply(&runtime, Some(view), None, None)
        .expect_err("apply must reject pin-only linked rail edit without partner clearance");
    assert!(pin_err.contains("Partner half"), "{pin_err}");
    assert_eq!(
        runtime.model().accepted.as_ref().unwrap().document.revision,
        initial_rev
    );

    // 2. Remove-only change on linked magnetic rail blocks Apply + can_apply when partner clearance is unavailable.
    controller.cancel(Some(view), None, None);
    controller
        .enter_from_snapshot(&accepted, &left_scope, 1, None)
        .expect("reenter deferred rail session");
    controller.remove_rail(&rail_id).expect("remove rail");
    dom.render_immediate_to_vec();
    controller
        .with_session(|s| {
            assert!(s.evaluator.partner_validation_error().is_some());
            let reason = s
                .commit_block_reason()
                .expect("removed linked rail edit must block without partner clearance");
            assert!(reason.contains("Partner half"), "{reason}");
        })
        .unwrap();
    assert!(
        !placement_view
            .read()
            .as_ref()
            .expect("placement view")
            .can_apply(),
        "can_apply must be false for removed linked rail when partner clearance is unavailable"
    );
    let remove_err = controller
        .apply(&runtime, Some(view), None, None)
        .expect_err("apply must reject removed linked rail without partner clearance");
    assert!(remove_err.contains("Partner half"), "{remove_err}");
    assert_eq!(
        runtime.model().accepted.as_ref().unwrap().document.revision,
        initial_rev
    );

    // 3. Unpinning and removing an existing Linked rail record both block Apply + can_apply when partner clearance is unavailable.
    controller.cancel(Some(view), None, None);
    controller
        .enter_from_snapshot(&accepted, &left_scope, 1, None)
        .expect("reenter deferred rail session for existing rail unpin");
    assert!(controller.toggle_pin(&existing_rail_id));
    dom.render_immediate_to_vec();
    controller
        .with_session(|s| {
            assert!(s.evaluator.partner_validation_error().is_some());
            let reason = s
                .commit_block_reason()
                .expect("unpinning existing linked rail must block without partner clearance");
            assert!(reason.contains("Partner half"), "{reason}");
        })
        .unwrap();
    assert!(
        !placement_view
            .read()
            .as_ref()
            .expect("placement view")
            .can_apply(),
        "can_apply must be false for unpinning existing linked rail when partner clearance is unavailable"
    );
    let existing_unpin_err = controller
        .apply(&runtime, Some(view), None, None)
        .expect_err("apply must reject unpinning existing linked rail without partner clearance");
    assert!(
        existing_unpin_err.contains("Partner half"),
        "{existing_unpin_err}"
    );
    assert_eq!(
        runtime.model().accepted.as_ref().unwrap().document.revision,
        initial_rev
    );

    controller.cancel(Some(view), None, None);
    controller
        .enter_from_snapshot(&accepted, &left_scope, 1, None)
        .expect("reenter deferred rail session for existing rail removal");
    controller
        .remove_rail(&existing_rail_id)
        .expect("remove existing linked rail");
    dom.render_immediate_to_vec();
    controller
        .with_session(|s| {
            assert!(s.evaluator.partner_validation_error().is_some());
            let reason = s
                .commit_block_reason()
                .expect("removing existing linked rail must block without partner clearance");
            assert!(reason.contains("Partner half"), "{reason}");
        })
        .unwrap();
    assert!(
        !placement_view
            .read()
            .as_ref()
            .expect("placement view")
            .can_apply(),
        "can_apply must be false for removing existing linked rail when partner clearance is unavailable"
    );
    let existing_remove_err = controller
        .apply(&runtime, Some(view), None, None)
        .expect_err("apply must reject removing existing linked rail without partner clearance");
    assert!(
        existing_remove_err.contains("Partner half"),
        "{existing_remove_err}"
    );
    assert_eq!(
        runtime.model().accepted.as_ref().unwrap().document.revision,
        initial_rev
    );
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn gesture_guidance_enforces_commit_eligibility_across_amber_red_incomplete_and_stale() {
    use super::super::gesture::{CaseDrag, CaseGestureContext, handle_case_gesture};
    use super::super::selection::CaseSelection;
    use crate::case_generation_lifecycle::CaseSceneFidelity;
    use crate::mechanical_settings::MechanicalSettingsState;
    use crate::runtime::CadScene;
    use crate::shared_viewer::{
        HandleGesturePhase, ViewerHandle, ViewerHandleTarget, ViewerIdentity,
    };
    use boardstudio_application::AcceptedSnapshot;
    use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::{
        PlacementDraft, PlacementEvaluator,
    };
    use boardstudio_web_ui_model::{Workspace, store::use_app_store_test_provider};

    fn make_scene(accepted: &AcceptedSnapshot, scope: &Scope) -> Rc<CadScene> {
        let (assembly, _) =
            resolved_mechanical_cached(accepted, scope).expect("resolved mechanical");
        Rc::new(CadScene {
            scope: scope.clone(),
            token: accepted.token,
            snapshot: accepted.clone(),
            result: Default::default(),
            prepared: Rc::new(
                boardstudio_core_kernel::case::prepare(&assembly.case)
                    .expect("prepared case for gesture constraints"),
            ),
            physical_fingerprint: None,
            mechanical: Some(Rc::new((*assembly).clone())),
            fidelity: CaseSceneFidelity::Exact,
            contours: Rc::from([]),
        })
    }

    type Bag = (
        PlacementDraftController,
        MechanicalSettingsState,
        Signal<Option<String>>,
        Signal<Option<Vec<ViewerHandle>>>,
        CaseSelection,
    );
    fn mount_bag(runtime: &Rc<Runtime>) -> (VirtualDom, Bag) {
        fn app() -> Element {
            let slot = use_context::<Rc<RefCell<Option<Bag>>>>();
            let mut store = use_app_store_test_provider(use_context::<Rc<Runtime>>());
            use_hook(move || store.workspace.set(Workspace::Case));
            let case_state = crate::workspace::use_case_workspace_state();
            let on_finding = use_callback(|_: String| {});
            let settings =
                crate::mechanical_settings::use_mechanical_settings(case_state, on_finding);
            let controller = use_placement_draft_controller();
            let gesture_msg = use_signal(|| None::<String>);
            let handle_preview = use_signal(|| None::<Vec<ViewerHandle>>);
            let selection = CaseSelection {
                layer: use_signal(|| None),
                display: use_signal(std::collections::BTreeMap::new),
            };
            *slot.borrow_mut() =
                Some((controller, settings, gesture_msg, handle_preview, selection));
            rsx! {}
        }
        let bag_slot: Rc<RefCell<Option<Bag>>> = Rc::new(RefCell::new(None));
        let mut dom = VirtualDom::new(app);
        dom.provide_root_context(runtime.clone());
        dom.provide_root_context(bag_slot.clone());
        dom.rebuild_to_vec();
        let bag = bag_slot.borrow().as_ref().unwrap().clone();
        (dom, bag)
    }

    // 1. Amber primary + red linked gasket support across deferred and instant gesture flows.
    let mut gk_mech = default_mech_config("board");
    gk_mech.architecture = EnclosureArchitecture::plate_tab_gasket_default();
    let gk_doc = TestDoc::new("m1-amber-plus-red-linked")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 120.0, y: 80.0 })
        .with(|doc| doc.mechanical = Some(gk_mech))
        .build();
    let gk_rt = new_native_runtime();
    gk_rt.open_project(gk_doc).unwrap();
    let gk_scope = gk_rt.scope().unwrap();
    let gk_accepted = gk_rt.model().accepted.unwrap();
    let gk_scene = make_scene(&gk_accepted, &gk_scope);
    let (_gk_dom, (gk_ctrl, gk_settings, gk_msg, gk_preview, gk_sel)) = mount_bag(&gk_rt);

    let gk_mech_asm = gk_scene.mechanical.as_ref().unwrap();
    let track = gk_mech_asm
        .gasket_tracks
        .iter()
        .find(|t| (t.end.x - t.start.x).abs() > 80.0)
        .expect("horizontal perimeter gasket track")
        .clone();
    let sup_template = gk_mech_asm
        .gasket_supports
        .iter()
        .find(|s| s.region_id == track.region_id && (s.tangent.x.abs() > 0.9))
        .unwrap_or(&gk_mech_asm.gasket_supports[0])
        .clone();
    let track_y = track.start.y;
    let mid_x = (track.start.x + track.end.x) * 0.5;
    let track_dx = track.end.x - track.start.x;
    let anchor_for_x = |x: f64| ((x - track.start.x) / track_dx).clamp(0.0, 1.0);
    let seed_track_and_supports = |tracks: &mut Vec<MechanicalGasketTrack>,
                                   draft: &mut PlacementDraft| {
        *tracks = vec![track.clone()];
        let base_sup = MechanicalGasketSupport {
            id: "g-left".into(),
            region_id: track.region_id.clone(),
            outline_key: sup_template.outline_key.clone(),
            at: Vec2 {
                x: mid_x - 45.0,
                y: track_y,
            },
            tangent: Vec2 { x: 1.0, y: 0.0 },
            normal: sup_template.normal,
            anchor: anchor_for_x(mid_x - 45.0),
            length: 10.0,
            width: sup_template.width,
            z: sup_template.z,
            thickness: sup_template.thickness,
            placement: None,
            fit_error: None,
            pair_id: Some("g-right".into()),
            mirror_axis: Some(mid_x),
            unlinked: false,
        };
        let g_right = MechanicalGasketSupport {
            id: "g-right".into(),
            at: Vec2 {
                x: mid_x + 45.0,
                y: track_y,
            },
            anchor: anchor_for_x(mid_x + 45.0),
            pair_id: Some("g-left".into()),
            ..base_sup.clone()
        };
        // Moving g-left to mid_x - 42 (half-len 5 -> right edge at mid_x - 37) leaves 0.25 mm
        // warning gap (< 0.5 mm) to g-warn (left edge at mid_x - 36.75), while moving g-right
        // to mid_x + 42 overlaps g-red (mid_x + 40).
        let g_warn = MechanicalGasketSupport {
            id: "g-warn".into(),
            at: Vec2 {
                x: mid_x - 31.75,
                y: track_y,
            },
            anchor: anchor_for_x(mid_x - 31.75),
            pair_id: None,
            mirror_axis: None,
            unlinked: true,
            ..base_sup.clone()
        };
        let g_red = MechanicalGasketSupport {
            id: "g-red".into(),
            at: Vec2 {
                x: mid_x + 40.0,
                y: track_y,
            },
            anchor: anchor_for_x(mid_x + 40.0),
            pair_id: None,
            mirror_axis: None,
            unlinked: true,
            ..base_sup.clone()
        };
        draft
            .candidates
            .retain(|c| !matches!(c.item, PlacementItem::GasketSupport { .. }));
        for sup in [base_sup, g_right, g_warn, g_red] {
            draft.candidates.push(PlacementCandidate {
                item: PlacementItem::GasketSupport { support: sup },
                pinned: false,
            });
        }
    };

    let gk_sup_id = sup_template.id.clone();
    let handle_primary = format!("gasket-handle:{gk_sup_id}");
    let gk_handles = vec![
        ViewerHandle {
            id: "gasket-handle:g-left".into(),
            x: (mid_x - 45.0) as f32,
            y: track_y as f32,
            z: 1.0,
            tangent_x: 1.0,
            tangent_y: 0.0,
            normal_x: sup_template.normal.x as f32,
            normal_y: sup_template.normal.y as f32,
            length: 10.0,
            invalid: false,
            target: ViewerHandleTarget::Gasket {
                support_id: "g-left".into(),
            },
        },
        ViewerHandle {
            id: handle_primary.clone(),
            x: (mid_x - 45.0) as f32,
            y: track_y as f32,
            z: 1.0,
            tangent_x: 1.0,
            tangent_y: 0.0,
            normal_x: sup_template.normal.x as f32,
            normal_y: sup_template.normal.y as f32,
            length: 10.0,
            invalid: false,
            target: ViewerHandleTarget::Gasket {
                support_id: gk_sup_id.clone(),
            },
        },
    ];
    let gk_gesture = Rc::new(RefCell::new(CaseDrag::default()));
    let gk_ident = ViewerIdentity {
        scope: gk_scope.clone(),
        snapshot_token: gk_accepted.token,
        revision: gk_accepted.document.revision,
        renderer_sequence: 1,
    };
    let make_gk_ctx = || CaseGestureContext {
        scene: &gk_scene,
        identity: &gk_ident,
        settings: Some(&gk_settings),
        handles: &gk_handles,
        gesture: &gk_gesture,
        preview: gk_preview,
        message: gk_msg,
        selection: gk_sel,
        runtime: &gk_rt,
        live_preview: true,
        placement: gk_ctrl,
        transient: None,
        bridge: None,
    };

    gk_ctrl
        .enter(&gk_rt, &gk_scope, 0, None, None, None)
        .unwrap();
    {
        let mut session_slot = gk_ctrl.session;
        let mut guard = session_slot.write();
        let s = guard.as_mut().unwrap();
        seed_track_and_supports(&mut s.tracks, &mut s.draft);
        s.base_draft = s.draft.clone();
        s.re_evaluate();
    }
    handle_case_gesture(
        make_gk_ctx(),
        HandleGesturePhase::Start,
        "gasket-handle:g-left",
        Some([(mid_x - 45.0) as f32, track_y as f32, 0.0]),
    );
    handle_case_gesture(
        make_gk_ctx(),
        HandleGesturePhase::Move,
        "gasket-handle:g-left",
        Some([(mid_x - 42.0) as f32, track_y as f32, 0.0]),
    );
    gk_ctrl
        .with_session(|s| {
            let left_obs = &s.evaluation_for("g-left").unwrap().obstacles;
            let right_obs = &s.evaluation_for("g-right").unwrap().obstacles;
            assert!(
                left_obs.iter().any(|o| o.near) && left_obs.iter().all(|o| o.near),
                "expected amber-only primary obstacles, got {left_obs:?}"
            );
            assert!(
                right_obs.iter().any(|o| !o.near),
                "expected red linked obstacle, got {right_obs:?}"
            );
        })
        .unwrap();
    handle_case_gesture(
        make_gk_ctx(),
        HandleGesturePhase::End,
        "gasket-handle:g-left",
        Some([(mid_x - 42.0) as f32, track_y as f32, 0.0]),
    );
    let gk_deferred_end = gk_msg().expect("deferred end message");
    assert!(
        !gk_deferred_end.contains("Apply to save")
            && gk_deferred_end.contains("adjust before applying"),
        "{gk_deferred_end}"
    );
    gk_ctrl.cancel(None, None, None);

    // Instant move on the same amber-primary + red-linked pair must never advertise save.
    handle_case_gesture(
        make_gk_ctx(),
        HandleGesturePhase::Start,
        &handle_primary,
        Some([(mid_x - 45.0) as f32, track_y as f32, 0.0]),
    );
    {
        let mut instant_slot = gk_ctrl.instant;
        let mut guard = instant_slot.write();
        let s = guard.as_mut().unwrap();
        seed_track_and_supports(&mut s.tracks, &mut s.draft);
        s.draft.candidates.iter_mut().for_each(|c| {
            if let PlacementItem::GasketSupport { support } = &mut c.item
                && support.id == "g-left"
            {
                support.id = gk_sup_id.clone();
            }
            if let PlacementItem::GasketSupport { support } = &mut c.item
                && support.id == "g-right"
            {
                support.pair_id = Some(gk_sup_id.clone());
            }
        });
        s.focus_ids = vec![gk_sup_id.clone(), "g-right".into()];
        s.base_draft = s.draft.clone();
        s.re_evaluate();
    }
    if let Some(drag) = gk_gesture.borrow_mut().as_mut() {
        let g_right_cand = gk_ctrl.candidate("g-right").unwrap();
        let prim_cand = gk_ctrl.candidate(&gk_sup_id).unwrap();
        drag.set_before(vec![prim_cand, g_right_cand]);
    }
    handle_case_gesture(
        make_gk_ctx(),
        HandleGesturePhase::Move,
        &handle_primary,
        Some([(mid_x - 42.0) as f32, track_y as f32, 0.0]),
    );
    gk_ctrl
        .with_instant(|s| {
            let primary_obs = &s.evaluation_for(&gk_sup_id).unwrap().obstacles;
            let right_obs = &s.evaluation_for("g-right").unwrap().obstacles;
            assert!(
                primary_obs.iter().any(|o| o.near) && primary_obs.iter().all(|o| o.near),
                "primary must stay amber-only, got {primary_obs:?}"
            );
            assert!(
                right_obs.iter().any(|o| !o.near),
                "linked partner must have red blocker, got {right_obs:?}"
            );
        })
        .unwrap();
    let instant_amber_red = gk_msg().expect("instant amber+red message");
    assert!(
        !instant_amber_red.contains("save")
            && instant_amber_red.contains("move to a clear position"),
        "{instant_amber_red}"
    );
    handle_case_gesture(
        make_gk_ctx(),
        HandleGesturePhase::Cancel,
        &handle_primary,
        None,
    );

    // 2. Incomplete battery fit, Stale session, and Clear pose through handle_case_gesture.
    let bat_rt = new_native_runtime();
    bat_rt.open_project(centered_battery_doc()).unwrap();
    let bat_scope = bat_rt.scope().unwrap();
    let bat_accepted = bat_rt.model().accepted.unwrap();
    let bat_scene = make_scene(&bat_accepted, &bat_scope);
    let (_bat_dom, (bat_ctrl, bat_settings, bat_msg, bat_preview, bat_sel)) = mount_bag(&bat_rt);
    let bat_handles = vec![
        ViewerHandle {
            id: "case-battery".into(),
            x: 50.0,
            y: 35.0,
            z: -1.6,
            tangent_x: 1.0,
            tangent_y: 0.0,
            normal_x: 0.0,
            normal_y: 1.0,
            length: 10.0,
            invalid: false,
            target: ViewerHandleTarget::Battery,
        },
        ViewerHandle {
            id: "case-mount:suspension/m2".into(),
            x: 80.0,
            y: 50.0,
            z: 1.0,
            tangent_x: 1.0,
            tangent_y: 0.0,
            normal_x: 0.0,
            normal_y: 1.0,
            length: 7.5,
            invalid: false,
            target: ViewerHandleTarget::Mount {
                owner: Collection::Suspension,
                mount_id: "m2".into(),
            },
        },
    ];
    let bat_gesture = Rc::new(RefCell::new(CaseDrag::default()));
    let bat_ident = ViewerIdentity {
        scope: bat_scope.clone(),
        snapshot_token: bat_accepted.token,
        revision: bat_accepted.document.revision,
        renderer_sequence: 1,
    };
    let make_bat_ctx = || CaseGestureContext {
        scene: &bat_scene,
        identity: &bat_ident,
        settings: Some(&bat_settings),
        handles: &bat_handles,
        gesture: &bat_gesture,
        preview: bat_preview,
        message: bat_msg,
        selection: bat_sel,
        runtime: &bat_rt,
        live_preview: true,
        placement: bat_ctrl,
        transient: None,
        bridge: None,
    };

    // Incomplete battery fit in deferred mode must withhold Apply guidance.
    bat_ctrl
        .enter(&bat_rt, &bat_scope, 2, None, None, None)
        .unwrap();
    {
        let mut session_slot = bat_ctrl.session;
        let mut guard = session_slot.write();
        let s = guard.as_mut().unwrap();
        s.evaluator = PlacementEvaluator::from_snapshot(
            Default::default(),
            &bat_accepted.document,
            &s.config,
        );
    }
    handle_case_gesture(
        make_bat_ctx(),
        HandleGesturePhase::Start,
        "case-battery",
        Some([50.0, 35.0, -1.6]),
    );
    handle_case_gesture(
        make_bat_ctx(),
        HandleGesturePhase::Move,
        "case-battery",
        Some([52.0, 35.0, -1.6]),
    );
    handle_case_gesture(
        make_bat_ctx(),
        HandleGesturePhase::End,
        "case-battery",
        Some([52.0, 35.0, -1.6]),
    );
    let incomplete_msg = bat_msg().expect("incomplete deferred end message");
    assert!(
        !incomplete_msg.contains("Apply to save")
            && incomplete_msg.contains("adjust before applying"),
        "{incomplete_msg}"
    );
    bat_ctrl.cancel(None, None, None);

    // Stale deferred session must withhold Apply guidance, even on clear mount move.
    bat_ctrl
        .enter(&bat_rt, &bat_scope, 1, None, None, None)
        .unwrap();
    {
        let mut session_slot = bat_ctrl.session;
        let mut guard = session_slot.write();
        guard.as_mut().unwrap().stale = Some(crate::placement_types::PlacementStaleReason {
            message: "Dimensions changed outside placement mode".into(),
            base_revision: 1,
            current_revision: 2,
            construction_changed: true,
        });
    }
    handle_case_gesture(
        make_bat_ctx(),
        HandleGesturePhase::Start,
        "case-mount:suspension/m2",
        Some([80.0, 50.0, 1.0]),
    );
    handle_case_gesture(
        make_bat_ctx(),
        HandleGesturePhase::Move,
        "case-mount:suspension/m2",
        Some([75.0, 50.0, 1.0]),
    );
    handle_case_gesture(
        make_bat_ctx(),
        HandleGesturePhase::End,
        "case-mount:suspension/m2",
        Some([75.0, 50.0, 1.0]),
    );
    let stale_msg = bat_msg().expect("stale deferred end message");
    assert!(
        !stale_msg.contains("Apply to save") && stale_msg.contains("adjust before applying"),
        "{stale_msg}"
    );
    bat_ctrl.cancel(None, None, None);

    // Clear deferred pose advertises Apply to save, and clear instant drag advertises save.
    bat_ctrl
        .enter(&bat_rt, &bat_scope, 1, None, None, None)
        .unwrap();
    handle_case_gesture(
        make_bat_ctx(),
        HandleGesturePhase::Start,
        "case-mount:suspension/m2",
        Some([80.0, 50.0, 1.0]),
    );
    handle_case_gesture(
        make_bat_ctx(),
        HandleGesturePhase::End,
        "case-mount:suspension/m2",
        Some([75.0, 50.0, 1.0]),
    );
    let clear_deferred_msg = bat_msg().expect("clear deferred end message");
    assert_eq!(
        clear_deferred_msg,
        "Draft position updated \u{2014} Apply to save."
    );
    bat_ctrl.cancel(None, None, None);

    handle_case_gesture(
        make_bat_ctx(),
        HandleGesturePhase::Start,
        "case-mount:suspension/m2",
        Some([80.0, 50.0, 1.0]),
    );
    handle_case_gesture(
        make_bat_ctx(),
        HandleGesturePhase::Move,
        "case-mount:suspension/m2",
        Some([75.0, 50.0, 1.0]),
    );
    assert_eq!(bat_msg().as_deref(), Some("Release to save position."));
    handle_case_gesture(
        make_bat_ctx(),
        HandleGesturePhase::Cancel,
        "case-mount:suspension/m2",
        None,
    );
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn pin_only_magnetic_rail_with_partner_collision_blocks_can_apply_and_apply() {
    use crate::mechanical_settings::{PlacementView, use_placement_view_provider};
    use crate::placement_types::PlacementDiffSummary;
    use boardstudio_core_mechanical::mechanical::features;
    use boardstudio_model::model::{
        GasketCarrier, GasketCompressionSpec, GasketStyle, MechanicalConstructionOwnership,
        PlateMode,
    };

    let mut left_mech = default_mech_config("board");
    left_mech.architecture = EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Pcb,
        plate_mode: PlateMode::Plated,
        compression: GasketCompressionSpec::poron_default(),
        closure: CaseClosureSpec::default_magnetic_rails(),
        tuning: Default::default(),
        pad: Default::default(),
        two_piece: None,
    };
    let baseline_doc = TestDoc::new("split-rail-pin-collision-baseline")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 100.0, y: 70.0 })
        .with(|d| d.mechanical = Some(left_mech.clone()))
        .build();
    let baseline_rt = new_native_runtime();
    baseline_rt.open_project(baseline_doc).unwrap();
    let (baseline_asm, _) = resolved_mechanical_cached(
        &baseline_rt.model().accepted.unwrap(),
        &baseline_rt.scope().unwrap(),
    )
    .expect("baseline magnetic rails");
    let target_rail = baseline_asm.magnetic_rails[0].clone();

    let construction = SharedEnclosureSpec::from_configuration(&left_mech);
    let mut right_mech = left_mech.clone();
    right_mech.board_id = "board-right".into();
    right_mech.mounts = vec![Mount {
        id: "partner-blocker".into(),
        kind: MountKind::Boss,
        at: Vec2 {
            x: -target_rail.channel_center.x,
            y: target_rail.channel_center.y,
        },
        hole_diameter: 2.2,
        boss_diameter: Some(6.0),
        height: Some(6.0),
    }];

    let mut doc = TestDoc::new("split-rail-pin-partner-collision")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 100.0, y: 70.0 })
        .board("board-right", &[])
        .rect_outline("board-right", Vec2::default(), Vec2 { x: 100.0, y: 70.0 })
        .build();
    doc.mechanical = Some(left_mech.clone());
    doc.hardware = Some(HardwareConfiguration {
        instances: vec![
            PhysicalBoardInstance {
                id: "left".into(),
                name: "Left".into(),
                board_id: "board".into(),
                half: "left".into(),
                role: String::new(),
                flipped: false,
                controller_part_id: None,
                mechanical: Some(left_mech),
                mechanical_disabled: false,
                construction_ownership: MechanicalConstructionOwnership::Pair,
                mechanical_identity_reservation: None,
            },
            PhysicalBoardInstance {
                id: "right".into(),
                name: "Right".into(),
                board_id: "board-right".into(),
                half: "right".into(),
                role: String::new(),
                flipped: true,
                controller_part_id: None,
                mechanical: Some(right_mech),
                mechanical_disabled: false,
                construction_ownership: MechanicalConstructionOwnership::Pair,
                mechanical_identity_reservation: None,
            },
        ],
        pairs: vec![MechanicalMirrorPair {
            id: "pair".into(),
            members: ["left".into(), "right".into()],
            construction,
            mapping: boardstudio_model::model::Pose2 {
                at: Vec2 { x: 0.0, y: 0.0 },
                rotation: 0.0,
            },
            construction_source: "left".into(),
            halves: None,
            features: vec![],
        }],
        ..Default::default()
    });
    features::validate(&doc).expect("valid split rail collision fixture");

    let runtime = new_native_runtime();
    runtime.open_project(doc).unwrap();
    let left_scope = Scope {
        instance_id: Some("left".into()),
        ..runtime.scope().unwrap()
    };
    let accepted = runtime.model().accepted.unwrap();
    let initial_rev = accepted.document.revision;

    fn app_with_placement_view() -> Element {
        let controller = use_placement_draft_controller();
        let transient = use_signal(TransientView::default);
        use_context_provider(|| controller);
        use_context_provider(|| transient);
        use_placement_view_provider(controller);
        rsx! {}
    }
    let mut dom = VirtualDom::new(app_with_placement_view);
    dom.rebuild_to_vec();
    let controller: PlacementDraftController = dom.runtime().consume_context(ScopeId::APP).unwrap();
    let view: Signal<TransientView> = dom.runtime().consume_context(ScopeId::APP).unwrap();
    let placement_view: PlacementView = dom.runtime().consume_context(ScopeId::APP).unwrap();
    let hole = boardstudio_web_runtime::test_support::block_on(
        crate::parts::load_mounting_hole_definition(),
    )
    .unwrap();
    controller.set_mounting_hole(Some(hole));

    controller
        .enter_from_snapshot(&accepted, &left_scope, 1, None)
        .expect("enter deferred rail session");
    assert!(controller.toggle_pin(&target_rail.id));
    dom.render_immediate_to_vec();
    controller
        .with_session(|s| {
            assert!(
                s.evaluator.partner_validation_error().is_none(),
                "partner snapshot must be loaded, got {:?}",
                s.evaluator.partner_validation_error()
            );
            let diff = PlacementDiffSummary::between(&s.base_draft, &s.draft);
            assert!(diff.added.is_empty());
            assert!(diff.moved.is_empty());
            assert!(diff.removed.is_empty());
            assert_eq!(diff.materialized, vec![target_rail.id.clone()]);
            assert!(diff.affects(&target_rail.id));
            let reason = s
                .commit_block_reason()
                .expect("pin-only rail edit with partner collision must block commit");
            assert!(reason.contains("Partner half"), "{reason}");
        })
        .unwrap();
    assert!(
        !placement_view
            .read()
            .as_ref()
            .expect("placement view")
            .can_apply(),
        "can_apply must be false for pin-only rail edit colliding on loaded partner"
    );
    let err = controller
        .apply(&runtime, Some(view), None, None)
        .expect_err("apply must reject pin-only rail edit colliding on loaded partner");
    assert!(err.contains("Partner half"), "{err}");
    assert_eq!(
        runtime.model().accepted.as_ref().unwrap().document.revision,
        initial_rev
    );
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn pinning_one_discrete_magnet_does_not_materialize_unpinned_conflicting_magnet() {
    use crate::mechanical_settings::{PlacementView, use_placement_view_provider};
    use crate::placement_types::PlacementDiffSummary;
    use boardstudio_core_mechanical::geometry2d::distance;
    use boardstudio_core_mechanical::mechanical::features;
    use boardstudio_core_mechanical::mechanical::inputs::effective_inputs;
    use boardstudio_model::mechanical::change::MechanicalTarget;
    use boardstudio_model::model::{
        GasketCarrier, GasketCompressionSpec, GasketStyle, MechanicalConstructionOwnership,
        PlateMode,
    };

    let mut left_mech = default_mech_config("board");
    left_mech.architecture = EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Pcb,
        plate_mode: PlateMode::Plated,
        compression: GasketCompressionSpec::poron_default(),
        closure: CaseClosureSpec::Magnets {
            diameter_mm: 3.0,
            depth_mm: 2.1,
            step_height_mm: 3.0,
            radial_clearance_mm: 0.2,
            min_per_half: 4,
        },
        tuning: Default::default(),
        pad: Default::default(),
        two_piece: None,
    };
    let baseline_doc = TestDoc::new("split-magnet-baseline")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 100.0, y: 70.0 })
        .with(|d| d.mechanical = Some(left_mech.clone()))
        .build();
    let baseline_rt = new_native_runtime();
    baseline_rt.open_project(baseline_doc).unwrap();
    let (baseline_asm, _) = resolved_mechanical_cached(
        &baseline_rt.model().accepted.unwrap(),
        &baseline_rt.scope().unwrap(),
    )
    .expect("baseline magnets resolve");
    let m_blocked = baseline_asm.suggested_mounts[0].mount.clone();
    let mirrored_blocked_at = Vec2 {
        x: -m_blocked.at.x,
        y: m_blocked.at.y,
    };
    let m_clear = baseline_asm
        .suggested_mounts
        .iter()
        .map(|c| &c.mount)
        .filter(|m| m.id != m_blocked.id)
        .max_by(|a, b| {
            let da = distance(a.at, m_blocked.at).min(distance(a.at, mirrored_blocked_at));
            let db = distance(b.at, m_blocked.at).min(distance(b.at, mirrored_blocked_at));
            da.total_cmp(&db)
        })
        .expect("alternate magnet far from partner blocker")
        .clone();
    assert!(
        distance(m_clear.at, m_blocked.at).min(distance(m_clear.at, mirrored_blocked_at)) > 20.0
    );

    let mirrored_clear_at = Vec2 {
        x: -m_clear.at.x,
        y: m_clear.at.y,
    };
    let mut right_pinned_closures: Vec<ClosureMount> = Vec::new();
    for site in &baseline_asm.closure_sites {
        if distance(site.center, mirrored_clear_at) <= 12.0
            || distance(site.center, mirrored_blocked_at) <= 12.0
            || right_pinned_closures
                .iter()
                .any(|existing| distance(site.center, existing.mount.at) <= 12.0)
        {
            continue;
        }
        right_pinned_closures.push(ClosureMount {
            kind: ClosureMountKind::Magnet,
            region_id: Some(site.region_id.clone()),
            mount: Mount {
                id: format!("right-mag-{}", right_pinned_closures.len()),
                kind: m_clear.kind.clone(),
                at: site.center,
                hole_diameter: m_clear.hole_diameter,
                boss_diameter: m_clear.boss_diameter,
                height: m_clear.height,
            },
        });
        if right_pinned_closures.len() == 4 {
            break;
        }
    }
    assert_eq!(right_pinned_closures.len(), 4);
    let right_pinned_ids: Vec<String> = right_pinned_closures
        .iter()
        .map(|c| c.mount.id.clone())
        .collect();

    let construction = SharedEnclosureSpec::from_configuration(&left_mech);
    let mut right_mech = left_mech.clone();
    right_mech.board_id = "board-right".into();
    right_mech.closure_mounts = Some(right_pinned_closures);
    right_mech.pinned_closure_mount_ids = Some(right_pinned_ids);
    right_mech.mounts = vec![Mount {
        id: "partner-blocker".into(),
        kind: MountKind::Boss,
        at: mirrored_blocked_at,
        hole_diameter: 2.2,
        boss_diameter: Some(6.0),
        height: Some(6.0),
    }];

    let mut doc = TestDoc::new("split-magnet-pin-filter")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 100.0, y: 70.0 })
        .board("board-right", &[])
        .rect_outline("board-right", Vec2::default(), Vec2 { x: 100.0, y: 70.0 })
        .build();
    doc.mechanical = Some(left_mech.clone());
    doc.hardware = Some(HardwareConfiguration {
        instances: vec![
            PhysicalBoardInstance {
                id: "left".into(),
                name: "Left".into(),
                board_id: "board".into(),
                half: "left".into(),
                role: String::new(),
                flipped: false,
                controller_part_id: None,
                mechanical: Some(left_mech),
                mechanical_disabled: false,
                construction_ownership: MechanicalConstructionOwnership::Pair,
                mechanical_identity_reservation: None,
            },
            PhysicalBoardInstance {
                id: "right".into(),
                name: "Right".into(),
                board_id: "board-right".into(),
                half: "right".into(),
                role: String::new(),
                flipped: true,
                controller_part_id: None,
                mechanical: Some(right_mech),
                mechanical_disabled: false,
                construction_ownership: MechanicalConstructionOwnership::Pair,
                mechanical_identity_reservation: None,
            },
        ],
        pairs: vec![MechanicalMirrorPair {
            id: "pair".into(),
            members: ["left".into(), "right".into()],
            construction,
            mapping: boardstudio_model::model::Pose2 {
                at: Vec2 { x: 0.0, y: 0.0 },
                rotation: 0.0,
            },
            construction_source: "left".into(),
            halves: None,
            features: vec![],
        }],
        ..Default::default()
    });
    features::validate(&doc).expect("valid split discrete magnet fixture");

    let runtime = new_native_runtime();
    runtime.open_project(doc).unwrap();
    let left_scope = Scope {
        instance_id: Some("left".into()),
        ..runtime.scope().unwrap()
    };
    let accepted = runtime.model().accepted.unwrap();
    let initial_rev = accepted.document.revision;

    fn app_with_placement_view() -> Element {
        let controller = use_placement_draft_controller();
        let transient = use_signal(TransientView::default);
        use_context_provider(|| controller);
        use_context_provider(|| transient);
        use_placement_view_provider(controller);
        rsx! {}
    }
    let mut dom = VirtualDom::new(app_with_placement_view);
    dom.rebuild_to_vec();
    let controller: PlacementDraftController = dom.runtime().consume_context(ScopeId::APP).unwrap();
    let view: Signal<TransientView> = dom.runtime().consume_context(ScopeId::APP).unwrap();
    let placement_view: PlacementView = dom.runtime().consume_context(ScopeId::APP).unwrap();
    let hole = boardstudio_web_runtime::test_support::block_on(
        crate::parts::load_mounting_hole_definition(),
    )
    .unwrap();
    controller.set_mounting_hole(Some(hole));

    // 1. Pin only m_clear: unpinned m_blocked must NOT be treated as materialized.
    controller
        .enter_from_snapshot(&accepted, &left_scope, 1, None)
        .expect("enter deferred magnet session");
    assert!(controller.toggle_pin(&m_clear.id));
    dom.render_immediate_to_vec();
    controller
        .with_session(|s| {
            assert!(
                s.evaluator.partner_validation_error().is_none(),
                "partner snapshot must be loaded, got {:?}",
                s.evaluator.partner_validation_error()
            );
            let diff = PlacementDiffSummary::between(&s.base_draft, &s.draft);
            assert_eq!(diff.materialized, vec![m_clear.id.clone()]);
            assert!(!diff.affects(&m_blocked.id));
            assert_eq!(s.commit_block_reason(), None);
        })
        .unwrap();
    assert!(
        placement_view
            .read()
            .as_ref()
            .expect("placement view")
            .can_apply(),
        "can_apply must allow pinning clear magnet without blocking on unpinned partner conflict"
    );
    let outcome = controller
        .apply(&runtime, Some(view), None, None)
        .expect("apply pinning only clear magnet");
    assert!(matches!(outcome, PlacementApplyOutcome::Applied));
    let after_clear = runtime.model().accepted.unwrap();
    assert_eq!(after_clear.document.revision, initial_rev + 1);
    let left_inputs = effective_inputs(
        &after_clear.document,
        &[],
        &MechanicalTarget::Instance {
            instance_id: "left".into(),
        },
    )
    .expect("effective inputs for left after magnet pin");
    let saved = left_inputs
        .configuration
        .closure_mounts
        .as_ref()
        .expect("persisted closure_mounts");
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].mount.id, m_clear.id);

    // 2. Fresh session on post-apply snapshot: pinning m_blocked MUST materialize and block.
    controller
        .enter_from_snapshot(&after_clear, &left_scope, 1, None)
        .expect("reenter deferred magnet session on post-apply snapshot");
    assert!(controller.toggle_pin(&m_blocked.id));
    dom.render_immediate_to_vec();
    controller
        .with_session(|s| {
            let diff = PlacementDiffSummary::between(&s.base_draft, &s.draft);
            assert_eq!(diff.materialized, vec![m_blocked.id.clone()]);
            let reason = s
                .commit_block_reason()
                .expect("pinning blocked magnet must report partner collision");
            assert!(reason.contains("Partner half"), "{reason}");
        })
        .unwrap();
    assert!(
        !placement_view
            .read()
            .as_ref()
            .expect("placement view")
            .can_apply(),
        "can_apply must be false when pinning conflicting magnet"
    );
    let err = controller
        .apply(&runtime, Some(view), None, None)
        .expect_err("apply must reject pinning conflicting magnet");
    assert!(err.contains("Partner half"), "{err}");
    assert_eq!(
        runtime.model().accepted.as_ref().unwrap().document.revision,
        initial_rev + 1
    );
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn regenerate_unpinned_refreshes_closure_metadata_after_external_plate_height_change() {
    let mut cfg = default_mech_config("board");
    cfg.architecture = EnclosureArchitecture::Rigid {
        integrated_plate_frame: false,
        bottom_style: boardstudio_model::model::MechanicalBottomStyle::Shell,
        middle_frame: false,
    };
    cfg.wall_thickness = 10.0;
    cfg.plate_to_pcb = 3.5;
    cfg.closure_mounts = None;

    let doc = TestDoc::new("regen-closure-metadata")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 140.0, y: 70.0 })
        .with(|d| d.mechanical = Some(cfg))
        .build();
    let runtime = new_native_runtime();
    runtime.open_project(doc).unwrap();
    let scope = runtime.scope().unwrap();
    let accepted_v1 = runtime.model().accepted.unwrap();

    let (_dom, controller, view) = mount_controller_dom();
    let hole = boardstudio_web_runtime::test_support::block_on(
        crate::parts::load_mounting_hole_definition(),
    )
    .unwrap();
    controller.set_mounting_hole(Some(hole));

    controller
        .enter_from_snapshot(&accepted_v1, &scope, 1, None)
        .expect("enter deferred session");

    let accepted_v2 = runtime
        .commit_with("raise plate_to_pcb externally", |accepted| {
            let mut next = (*accepted.document).clone();
            next.mechanical.as_mut().unwrap().plate_to_pcb = 5.5;
            Resolution::submit(
                vec!["board".into()],
                EditOperation::ReplaceDocument {
                    document: Box::new(next),
                },
            )
        })
        .unwrap();

    controller
        .regenerate_unpinned(&accepted_v2, &scope)
        .expect("regenerate after external height edit");

    let closure_id = controller
        .with_session(|s| {
            assert!((s.config.plate_to_pcb - 5.5).abs() < 1e-6);
            s.draft
                .candidates
                .iter()
                .find_map(|c| match &c.item {
                    PlacementItem::Mount {
                        mount,
                        collection: boardstudio_core_mechanical::mechanical::change::MountCollection::Closure,
                    } => Some(mount.id.clone()),
                    _ => None,
                })
                .expect("regenerated closure")
        })
        .unwrap();
    {
        let mut slot = controller.session;
        let mut guard = slot.write();
        let session = guard.as_mut().unwrap();
        assert!(session.draft.remove(&closure_id));
        session.re_evaluate();
    }
    let expected_height = controller
        .with_session(|s| {
            assert!(s.draft.will_materialize_unauthored_closures(&s.base_draft));
            let floor_z = s
                .evaluator
                .candidate_floor_z(&s.draft)
                .expect("candidate floor_z");
            5.5 - floor_z
        })
        .unwrap();

    let outcome = controller
        .apply(&runtime, Some(view), None, None)
        .expect("apply after regenerate applies updated closure heights");
    assert!(matches!(outcome, PlacementApplyOutcome::Applied));
    let applied = runtime.model().accepted.unwrap();
    let closures = applied
        .document
        .mechanical
        .as_ref()
        .and_then(|m| m.closure_mounts.as_ref())
        .expect("persisted closure_mounts");
    assert!(!closures.is_empty());
    for closure in closures {
        let height = closure.mount.height.expect("closure boss height");
        assert!(
            (height - expected_height).abs() < 1e-4,
            "expected refreshed height {expected_height}, got {height}"
        );
    }
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn phase_2_solver_ui_summary_can_apply_and_compiler_agree_on_stackable_protected_unknown_and_max_height()
 {
    use crate::mechanical_settings::{PlacementView, use_placement_view_provider};
    use crate::placement_types::format_mm_with_violation_precision;
    use boardstudio_core_mechanical::mechanical::battery_fit::BatteryBlockReason;
    use boardstudio_model::model::{
        MechanicalBattery, MechanicalPartProfile, Part, PartDefinition, PartGenerator, PartKind,
        Pose2, Side,
    };

    fn make_base_doc(id: &str) -> ProjectDoc {
        let mut mech = default_mech_config("board");
        mech.architecture = EnclosureArchitecture::Rigid {
            integrated_plate_frame: false,
            bottom_style: boardstudio_model::model::MechanicalBottomStyle::Shell,
            middle_frame: false,
        };
        mech.wall_thickness = 10.0;
        mech.closure_mounts = None;
        mech.battery = Some(MechanicalBattery {
            cable_width: Some(2.0),
            size: boardstudio_model::model::Vec3 {
                x: 24.0,
                y: 12.0,
                z: 6.0,
            },
            at: Vec2 { x: 25.0, y: 20.0 },
            cable_exit: Vec2 { x: 37.0, y: 20.0 },
            angle_deg: 0.0,
            recess_in_wedge: false,
            follow_underside: false,
            recess_in_floor: false,
            preset: None,
            placement: boardstudio_model::model::BatteryPlacement::Manual,
        });
        TestDoc::new(id)
            .board("board", &["sw9"])
            .rect_outline(
                "board",
                Vec2 { x: 70.0, y: 35.0 },
                Vec2 { x: 140.0, y: 70.0 },
            )
            .part("sw9", 95.0, 35.0)
            .with(|d| {
                d.definitions[0].kind = PartKind::Switch;
                d.definitions[0].generator = Some(PartGenerator {
                    source: "ceoloide/switch_mx".into(),
                    version: "1".into(),
                    parameters: Default::default(),
                });
                d.parts[0].generator_parameters = Some(std::collections::BTreeMap::from([(
                    "hotswap".to_owned(),
                    serde_json::json!(true),
                )]));
                d.mechanical = Some(mech);
            })
            .build()
    }

    fn mount_dom_with_view() -> (
        VirtualDom,
        PlacementDraftController,
        Signal<TransientView>,
        PlacementView,
    ) {
        fn app() -> Element {
            let controller = use_placement_draft_controller();
            let transient = use_signal(TransientView::default);
            use_context_provider(|| controller);
            use_context_provider(|| transient);
            use_placement_view_provider(controller);
            rsx! {}
        }
        let mut dom = VirtualDom::new(app);
        dom.rebuild_to_vec();
        let controller = dom.runtime().consume_context(ScopeId::APP).unwrap();
        let view = dom.runtime().consume_context(ScopeId::APP).unwrap();
        let placement_view: PlacementView = dom.runtime().consume_context(ScopeId::APP).unwrap();
        (dom, controller, view, placement_view)
    }

    fn add_part_with_volume(
        doc: &mut ProjectDoc,
        part_id: &str,
        def_id: &str,
        kind: PartKind,
        at: Vec2,
        volume: Option<(f64, f64)>,
        plate_to_pcb: f64,
    ) {
        doc.definitions.push(PartDefinition {
            hardware_profile: None,
            input_profile: None,
            id: def_id.into(),
            name: def_id.into(),
            kind,
            keycap: None,
            envelope_source: None,
            kicad_source: None,
            terminals: Default::default(),
            matrix_terminals: None,
            envelope_notice: None,
            courtyard: vec![
                Vec2 { x: -3.0, y: -3.0 },
                Vec2 { x: 3.0, y: -3.0 },
                Vec2 { x: 3.0, y: 3.0 },
                Vec2 { x: -3.0, y: 3.0 },
            ],
            pads: vec![],
            models: None,
            generator: None,
            mechanical_profile: volume.map(|(z, height)| MechanicalPartProfile {
                definition_id: def_id.into(),
                source: "test".into(),
                source_geometry: None,
                switch_family: None,
                socket: None,
                socket_layout: None,
                plate_to_pcb,
                supported_thickness: None,
                cutouts: vec![],
                pcb_holes: None,
                openings: None,
                clearances: None,
                clearance_volumes: Some(vec![boardstudio_model::model::CaseOpening {
                    points: vec![
                        Vec2 { x: -3.0, y: -3.0 },
                        Vec2 { x: 3.0, y: -3.0 },
                        Vec2 { x: 3.0, y: 3.0 },
                        Vec2 { x: -3.0, y: 3.0 },
                    ],
                    z,
                    height,
                }]),
                underside_purpose: None,
            }),
            port_interfaces: vec![],
            mounting_tabs: vec![],
            top_interfaces: vec![],
        });
        doc.parts.push(Part {
            keycap: None,
            outline: None,
            id: part_id.into(),
            definition_id: def_id.into(),
            reference: part_id.to_uppercase(),
            pose: Pose2 { at, rotation: 0.0 },
            side: Side::Back,
            anchor: None,
            locked: None,
            properties: None,
            generator_parameters: None,
        });
        doc.boards[0].part_ids.push(part_id.into());
    }

    let hole = boardstudio_web_runtime::test_support::block_on(
        crate::parts::load_mounting_hole_definition(),
    )
    .unwrap();

    // 1. Tall Stackable passive: fits underneath, allows Apply, 1 Undo restores, Redo reapplies, compiler matches.
    let mut stack_doc = make_base_doc("stackable-fit");
    let p2p = stack_doc.mechanical.as_ref().unwrap().plate_to_pcb;
    add_part_with_volume(
        &mut stack_doc,
        "r_tall",
        "tall-passive-def",
        PartKind::Passive,
        Vec2 { x: 55.0, y: 35.0 },
        Some((-3.5, 1.9)),
        p2p,
    );
    let stack_rt = new_native_runtime();
    stack_rt.open_project(stack_doc).unwrap();
    let stack_scope = stack_rt.scope().unwrap();
    let stack_accepted = stack_rt.model().accepted.unwrap();
    let initial_pos = stack_accepted
        .document
        .mechanical
        .as_ref()
        .unwrap()
        .battery
        .as_ref()
        .unwrap()
        .at;
    let initial_height = resolved_mechanical_cached(&stack_accepted, &stack_scope)
        .unwrap()
        .0
        .enclosure_height_mm
        .unwrap();

    let (mut dom, controller, view, placement_view) = mount_dom_with_view();
    controller.set_mounting_hole(Some(hole.clone()));
    controller
        .enter_from_snapshot(&stack_accepted, &stack_scope, 1, None)
        .expect("enter stackable session");
    controller
        .set_item_position("battery", Vec2 { x: 55.0, y: 35.0 })
        .expect("move under tall Stackable passive");
    dom.render_immediate_to_vec();
    let pv = placement_view.read().clone().expect("placement view");
    assert!(
        pv.can_apply(),
        "tall Stackable passive must allow Apply: {pv:#?}"
    );
    let summary = pv.battery_summary.as_ref().expect("battery summary");
    assert!(!summary.blocked, "unexpected blocker: {summary:?}");
    assert!(matches!(
        controller.apply(&stack_rt, Some(view), None, None),
        Ok(PlacementApplyOutcome::Applied)
    ));
    let applied_stack = stack_rt.model().accepted.unwrap();
    let (applied_asm, _) = resolved_mechanical_cached(&applied_stack, &stack_scope).unwrap();
    assert!(
        !applied_asm.generation_blocked,
        "compiler agrees Stackable fit succeeds: {:?}",
        applied_asm.diagnostics
    );
    let undone = stack_rt.undo().expect("1 Undo restores battery");
    assert_eq!(
        undone
            .document
            .mechanical
            .as_ref()
            .unwrap()
            .battery
            .as_ref()
            .unwrap()
            .at,
        initial_pos
    );
    assert!(
        (resolved_mechanical_cached(&undone, &stack_scope)
            .unwrap()
            .0
            .enclosure_height_mm
            .unwrap()
            - initial_height)
            .abs()
            < 1e-6
    );
    let redone = stack_rt.redo().expect("Redo reapplies Stackable move");
    assert_eq!(
        redone
            .document
            .mechanical
            .as_ref()
            .unwrap()
            .battery
            .as_ref()
            .unwrap()
            .at,
        Vec2 { x: 55.0, y: 35.0 }
    );

    // 2. Shallow Protected control under neighboring SW9: solver, UI summary, can_apply, and compiler all block.
    let mut prot_doc = make_base_doc("protected-under-sw9");
    add_part_with_volume(
        &mut prot_doc,
        "enc1",
        "shallow-enc-def",
        PartKind::Encoder,
        Vec2 { x: 95.0, y: 35.0 },
        Some((-2.0, 0.4)),
        p2p,
    );
    let prot_rt = new_native_runtime();
    prot_rt.open_project(prot_doc).unwrap();
    let prot_scope = prot_rt.scope().unwrap();
    let prot_accepted = prot_rt.model().accepted.unwrap();
    let (mut dom_prot, ctrl_prot, view_prot, pv_prot) = mount_dom_with_view();
    ctrl_prot.set_mounting_hole(Some(hole.clone()));
    ctrl_prot
        .enter_from_snapshot(&prot_accepted, &prot_scope, 1, None)
        .unwrap();
    ctrl_prot
        .set_item_position("battery", Vec2 { x: 95.0, y: 35.0 })
        .unwrap();
    dom_prot.render_immediate_to_vec();
    let pv = pv_prot.read().clone().unwrap();
    assert!(
        !pv.can_apply(),
        "shallow Protected under SW9 must block Apply"
    );
    let summary = pv.battery_summary.as_ref().unwrap();
    assert!(summary.blocked);
    assert!(summary.status_label.contains("ENC1"));
    assert!(
        ctrl_prot
            .apply(&prot_rt, Some(view_prot), None, None)
            .is_err()
    );
    let mut prot_check = (*prot_accepted.document).clone();
    let bat = prot_check
        .mechanical
        .as_mut()
        .unwrap()
        .battery
        .as_mut()
        .unwrap();
    bat.cable_exit.x += 95.0 - bat.at.x;
    bat.at = Vec2 { x: 95.0, y: 35.0 };
    let (prot_compiler, _) = boardstudio_core_mechanical::mechanical::resolve_accepted(
        &prot_check,
        &[],
        None,
        &mut Default::default(),
    );
    assert!(
        prot_compiler.generation_blocked
            && prot_compiler
                .diagnostics
                .iter()
                .any(|d| d.id == "mechanical:component-battery:enc1"),
        "compiler agrees shallow Protected under SW9 blocks: {:?}",
        prot_compiler.diagnostics
    );

    // 3. UnknownObstacle (MissingGeometry courtyard-only): blocked across solver, UI summary, can_apply, and compiler.
    let mut unk_doc = make_base_doc("unknown-obstacle");
    add_part_with_volume(
        &mut unk_doc,
        "unk1",
        "courtyard-only-def",
        PartKind::Passive,
        Vec2 { x: 60.0, y: 35.0 },
        None,
        p2p,
    );
    let unk_rt = new_native_runtime();
    unk_rt.open_project(unk_doc).unwrap();
    let unk_scope = unk_rt.scope().unwrap();
    let unk_accepted = unk_rt.model().accepted.unwrap();
    let (mut dom_unk, ctrl_unk, view_unk, pv_unk) = mount_dom_with_view();
    ctrl_unk.set_mounting_hole(Some(hole.clone()));
    ctrl_unk
        .enter_from_snapshot(&unk_accepted, &unk_scope, 1, None)
        .unwrap();
    ctrl_unk
        .set_item_position("battery", Vec2 { x: 60.0, y: 35.0 })
        .unwrap();
    dom_unk.render_immediate_to_vec();
    let pv = pv_unk.read().clone().unwrap();
    assert!(!pv.can_apply(), "Unknown obstacle must block Apply");
    let summary = pv.battery_summary.as_ref().unwrap();
    assert!(summary.blocked);
    assert!(
        summary.status_label.contains("uncharacterized"),
        "unexpected Unknown status_label: {:?}",
        summary.status_label
    );
    assert!(ctrl_unk.apply(&unk_rt, Some(view_unk), None, None).is_err());
    let mut unk_check = (*unk_accepted.document).clone();
    let bat = unk_check
        .mechanical
        .as_mut()
        .unwrap()
        .battery
        .as_mut()
        .unwrap();
    bat.cable_exit.x += 60.0 - bat.at.x;
    bat.at = Vec2 { x: 60.0, y: 35.0 };
    let (unk_compiler, _) = boardstudio_core_mechanical::mechanical::resolve_accepted(
        &unk_check,
        &[],
        None,
        &mut Default::default(),
    );
    assert!(
        unk_compiler.generation_blocked
            && unk_compiler
                .diagnostics
                .iter()
                .any(|d| d.id == "mechanical:battery-unknown-obstacle:unk1"),
        "compiler agrees Unknown obstacle blocks: {:?}",
        unk_compiler.diagnostics
    );

    // 4. ExceedsMaxHeight near-boundary (0.02 mm): 2-decimal precision, blocks Apply, moving clear succeeds + 1 Undo + save/reopen.
    let mut sw9_probe = make_base_doc("sw9-probe");
    {
        let bat = sw9_probe
            .mechanical
            .as_mut()
            .unwrap()
            .battery
            .as_mut()
            .unwrap();
        bat.cable_exit.x += 95.0 - bat.at.x;
        bat.at = Vec2 { x: 95.0, y: 35.0 };
    }
    let sw9_rt = new_native_runtime();
    sw9_rt.open_project(sw9_probe).unwrap();
    let sw9_h =
        resolved_mechanical_cached(&sw9_rt.model().accepted.unwrap(), &sw9_rt.scope().unwrap())
            .unwrap()
            .0
            .enclosure_height_mm
            .unwrap();
    let limit = sw9_h - 0.02;

    let mut cap_doc = make_base_doc("max-height-near-boundary");
    cap_doc
        .mechanical
        .as_mut()
        .unwrap()
        .exterior_profile
        .max_height_mm = Some(limit);
    let cap_rt = new_native_runtime();
    cap_rt.open_project(cap_doc).unwrap();
    let cap_scope = cap_rt.scope().unwrap();
    let cap_accepted = cap_rt.model().accepted.unwrap();
    let (mut dom_cap, ctrl_cap, view_cap, pv_cap) = mount_dom_with_view();
    ctrl_cap.set_mounting_hole(Some(hole));
    ctrl_cap
        .enter_from_snapshot(&cap_accepted, &cap_scope, 1, None)
        .unwrap();

    // Move under SW9 -> triggers ExceedsMaxHeight by exactly 0.02 mm.
    ctrl_cap
        .set_item_position("battery", Vec2 { x: 95.0, y: 35.0 })
        .unwrap();
    dom_cap.render_immediate_to_vec();
    let blocked_pv = pv_cap.read().clone().unwrap();
    assert!(
        !blocked_pv.can_apply(),
        "0.02 mm over-limit move must block Apply"
    );
    let req_txt = format_mm_with_violation_precision(sw9_h, sw9_h, limit);
    let expected_headline = format!("Exceeds limit by 0.02 mm · needs {req_txt} mm");
    assert_eq!(
        blocked_pv.battery_summary.as_ref().unwrap().status_label,
        expected_headline
    );
    assert!(ctrl_cap.apply(&cap_rt, Some(view_cap), None, None).is_err());
    ctrl_cap
        .with_session(|s| {
            let eval = s.evaluation_for("battery").unwrap();
            let fit = eval.battery_fit.as_ref().unwrap();
            assert!(
                fit.findings
                    .iter()
                    .any(|f| matches!(f.reason, BatteryBlockReason::ExceedsMaxHeight { .. }))
            );
        })
        .unwrap();

    // Compiler also rejects the over-limit SW9 pose with "enclosure-max-height".
    let mut cap_over_check = (*cap_accepted.document).clone();
    let bat = cap_over_check
        .mechanical
        .as_mut()
        .unwrap()
        .battery
        .as_mut()
        .unwrap();
    bat.cable_exit.x += 95.0 - bat.at.x;
    bat.at = Vec2 { x: 95.0, y: 35.0 };
    let (cap_compiler_err, cap_ir_err) = boardstudio_core_mechanical::mechanical::resolve_accepted(
        &cap_over_check,
        &[],
        None,
        &mut Default::default(),
    );
    assert!(
        cap_compiler_err.generation_blocked
            && cap_ir_err.is_none()
            && cap_compiler_err
                .diagnostics
                .iter()
                .any(|d| d.id == "mechanical:enclosure-max-height")
    );

    // Move to compliant flush spot -> clears ExceedsMaxHeight, applies in 1 Undo step, survives JSON save/reopen.
    ctrl_cap
        .set_item_position("battery", Vec2 { x: 35.0, y: 20.0 })
        .unwrap();
    dom_cap.render_immediate_to_vec();
    let ok_pv = pv_cap.read().clone().unwrap();
    assert!(ok_pv.can_apply(), "compliant flush move restores Apply");
    assert!(matches!(
        ctrl_cap.apply(&cap_rt, Some(view_cap), None, None),
        Ok(PlacementApplyOutcome::Applied)
    ));
    let cap_applied = cap_rt.model().accepted.unwrap();
    let saved_json = serde_json::to_string(&*cap_applied.document).unwrap();
    let reopened: ProjectDoc = serde_json::from_str(&saved_json).unwrap();
    assert_eq!(
        reopened
            .mechanical
            .as_ref()
            .unwrap()
            .exterior_profile
            .max_height_mm,
        Some(limit)
    );
    let undone_cap = cap_rt.undo().unwrap();
    assert_eq!(
        undone_cap
            .document
            .mechanical
            .as_ref()
            .unwrap()
            .battery
            .as_ref()
            .unwrap()
            .at,
        Vec2 { x: 25.0, y: 20.0 }
    );
}

#[test]
fn phase3b_find_thinner_placement_preview_accept_dismiss_blocked_and_pinned_safety() {
    use crate::placement_types::BatteryProposalState;
    use boardstudio_model::model::{
        MechanicalBattery, Mount, MountKind, PartGenerator, PartKind, Vec3,
    };

    let hole = boardstudio_web_runtime::test_support::block_on(
        crate::parts::load_mounting_hole_definition(),
    )
    .unwrap();

    // Tall SW9 pin hangs over (95, 35) while flush open board exists near (35, 25).
    // Include one suspension mount `m1` so peer preservation and Suggest safety are covered.
    let mut mech = default_mech_config("board");
    mech.architecture = EnclosureArchitecture::Rigid {
        integrated_plate_frame: false,
        bottom_style: boardstudio_model::model::MechanicalBottomStyle::Shell,
        middle_frame: false,
    };
    mech.wall_thickness = 10.0;
    mech.closure_mounts = None;
    mech.mounts = vec![Mount {
        id: "m1".into(),
        kind: MountKind::Hole,
        at: Vec2 { x: 20.0, y: 55.0 },
        hole_diameter: 2.2,
        boss_diameter: Some(4.5),
        height: Some(3.0),
    }];
    mech.battery = Some(MechanicalBattery {
        cable_width: Some(2.0),
        size: Vec3 {
            x: 24.0,
            y: 12.0,
            z: 6.0,
        },
        at: Vec2 { x: 95.0, y: 35.0 },
        cable_exit: Vec2 { x: 109.0, y: 35.0 },
        angle_deg: 0.0,
        recess_in_wedge: false,
        follow_underside: false,
        recess_in_floor: false,
        preset: None,
        placement: boardstudio_model::model::BatteryPlacement::Manual,
    });
    let doc = TestDoc::new("phase3b-search-preview")
        .board("board", &["sw9"])
        .rect_outline(
            "board",
            Vec2 { x: 70.0, y: 35.0 },
            Vec2 { x: 140.0, y: 70.0 },
        )
        .part("sw9", 95.0, 35.0)
        .with(|d| {
            d.definitions[0].kind = PartKind::Switch;
            d.definitions[0].generator = Some(PartGenerator {
                source: "ceoloide/switch_mx".into(),
                version: "1".into(),
                parameters: Default::default(),
            });
            d.parts[0].generator_parameters = Some(std::collections::BTreeMap::from([(
                "hotswap".to_owned(),
                serde_json::json!(true),
            )]));
            d.mechanical = Some(mech);
        })
        .build();

    let runtime = new_native_runtime();
    runtime.open_project(doc.clone()).unwrap();
    let scope = runtime.scope().unwrap();
    let accepted = runtime.model().accepted.unwrap();
    let (mut dom, controller, view) = mount_controller_dom();
    controller.set_mounting_hole(Some(hole.clone()));
    controller
        .enter_from_snapshot(&accepted, &scope, 2, None)
        .unwrap();

    // Pending peer mount move before running battery search.
    let moved_mount = Vec2 { x: 24.0, y: 55.0 };
    controller.set_item_position("m1", moved_mount).unwrap();
    controller.select_item(Some("battery".into()));

    // Preview does NOT mutate draft; dismiss keeps both peer move and original battery pose.
    controller.find_thinner_battery_placement().unwrap();
    controller
        .with_session(|s| {
            assert!(
                matches!(s.battery_proposal, BatteryProposalState::Candidate(ref p) if !p.from_blocked && p.height_saving_mm.is_some_and(|sv| sv > 0.5)),
                "expected thinner candidate preview: {:?}",
                s.battery_proposal
            );
            assert_eq!(s.draft.battery().unwrap().at, Vec2 { x: 95.0, y: 35.0 });
            assert_eq!(s.draft.get("m1").unwrap().item.at(), moved_mount);
        })
        .unwrap();

    controller.dismiss_battery_proposal();
    controller
        .with_session(|s| {
            assert_eq!(s.battery_proposal, BatteryProposalState::Idle);
            assert_eq!(s.draft.battery().unwrap().at, Vec2 { x: 95.0, y: 35.0 });
            assert_eq!(s.draft.get("m1").unwrap().item.at(), moved_mount);
        })
        .unwrap();

    // Accept updates only battery in draft, leaves Apply as sole commit, then commits atomically.
    controller.find_thinner_battery_placement().unwrap();
    let base_rev = runtime.model().accepted.unwrap().document.revision;
    controller.accept_battery_proposal().unwrap();
    assert_eq!(
        runtime.model().accepted.unwrap().document.revision,
        base_rev
    );
    let accepted_bat_at = controller
        .with_session(|s| {
            assert_eq!(s.battery_proposal, BatteryProposalState::Idle);
            assert_eq!(s.draft.get("m1").unwrap().item.at(), moved_mount);
            let at = s.draft.battery().unwrap().at;
            assert_ne!(at, Vec2 { x: 95.0, y: 35.0 });
            assert!(s.battery_section.is_some());
            at
        })
        .unwrap();

    // Unrelated Suggest / regenerate_unpinned must never move the pinned battery.
    let cur_accepted = runtime.model().accepted.unwrap();
    controller
        .regenerate_unpinned(&cur_accepted, &scope)
        .unwrap();
    controller
        .with_session(|s| {
            assert_eq!(s.draft.battery().unwrap().at, accepted_bat_at);
        })
        .unwrap();

    // Apply creates 1 Undo step covering both battery and peer mount.
    assert!(matches!(
        controller.apply(&runtime, Some(view), None, None),
        Ok(PlacementApplyOutcome::Applied)
    ));
    let committed = runtime.model().accepted.unwrap();
    assert_eq!(committed.document.revision, base_rev + 1);
    assert_eq!(
        committed
            .document
            .mechanical
            .as_ref()
            .unwrap()
            .battery
            .as_ref()
            .unwrap()
            .at,
        accepted_bat_at
    );
    let _ = runtime.undo().unwrap();
    assert_eq!(
        runtime
            .model()
            .accepted
            .unwrap()
            .document
            .mechanical
            .as_ref()
            .unwrap()
            .battery
            .as_ref()
            .unwrap()
            .at,
        Vec2 { x: 95.0, y: 35.0 }
    );

    // Already at optimal pose -> NoImprovement; manual edit/freshness stale clears proposal.
    let mut flush_doc = doc.clone();
    flush_doc
        .mechanical
        .as_mut()
        .unwrap()
        .battery
        .as_mut()
        .unwrap()
        .at = accepted_bat_at;
    flush_doc
        .mechanical
        .as_mut()
        .unwrap()
        .battery
        .as_mut()
        .unwrap()
        .cable_exit = Vec2 {
        x: accepted_bat_at.x + 14.0,
        y: accepted_bat_at.y,
    };
    // Run against a thin flush doc where battery already sits away from sw9.
    runtime.open_project(flush_doc).unwrap();
    let flush_scope = runtime.scope().unwrap();
    let flush_acc = runtime.model().accepted.unwrap();
    controller
        .enter_from_snapshot(&flush_acc, &flush_scope, 2, None)
        .unwrap();
    controller.find_thinner_battery_placement().unwrap();
    controller
        .with_session(|s| {
            assert!(
                matches!(
                    s.battery_proposal,
                    BatteryProposalState::NoImprovement { .. }
                ),
                "expected NoImprovement at best evaluated pose: {:?}",
                s.battery_proposal
            );
        })
        .unwrap();
    controller
        .set_item_position("battery", Vec2 { x: 30.0, y: 20.0 })
        .unwrap();
    controller
        .with_session(|s| assert_eq!(s.battery_proposal, BatteryProposalState::Idle))
        .unwrap();

    // Blocked battery start (`wall` collision / protected encoder under battery) recovers via Find a fit.
    let mut blocked_doc = doc;
    blocked_doc
        .mechanical
        .as_mut()
        .unwrap()
        .battery
        .as_mut()
        .unwrap()
        .at = Vec2 { x: 1.0, y: 35.0 };
    blocked_doc
        .mechanical
        .as_mut()
        .unwrap()
        .battery
        .as_mut()
        .unwrap()
        .cable_exit = Vec2 { x: 15.0, y: 35.0 };
    runtime.open_project(blocked_doc.clone()).unwrap();
    let b_scope = runtime.scope().unwrap();
    let b_acc = runtime.model().accepted.unwrap();
    controller
        .enter_from_snapshot(&b_acc, &b_scope, 2, None)
        .unwrap();
    controller
        .with_session(|s| assert!(s.is_battery_blocked()))
        .unwrap();
    controller.find_thinner_battery_placement().unwrap();
    controller
        .with_session(|s| {
            assert!(
                matches!(
                    s.battery_proposal,
                    BatteryProposalState::Candidate(ref p) if p.from_blocked && p.height_saving_mm.is_none()
                ),
                "blocked start should recover feasible Candidate: {:?}",
                s.battery_proposal
            );
        })
        .unwrap();

    // Impossible oversized battery produces NoFeasibleFit.
    let mut impossible_doc = blocked_doc;
    let bat_mut = impossible_doc
        .mechanical
        .as_mut()
        .unwrap()
        .battery
        .as_mut()
        .unwrap();
    bat_mut.size.x = 220.0;
    bat_mut.size.y = 180.0;
    runtime.open_project(impossible_doc).unwrap();
    let imp_scope = runtime.scope().unwrap();
    let imp_acc = runtime.model().accepted.unwrap();
    controller
        .enter_from_snapshot(&imp_acc, &imp_scope, 2, None)
        .unwrap();
    controller.find_thinner_battery_placement().unwrap();
    controller
        .with_session(|s| {
            assert!(
                matches!(
                    s.battery_proposal,
                    BatteryProposalState::NoFeasibleFit { .. }
                ),
                "oversized cell must report NoFeasibleFit: {:?}",
                s.battery_proposal
            );
        })
        .unwrap();
    let _ = dom.render_immediate_to_vec();
}

#[test]
fn phase3c_height_map_lifecycle_cache_reuse_degrade_and_cancel() {
    use boardstudio_core_mechanical::mechanical::battery_height_map::HeightMapResolution;

    let hole = boardstudio_web_runtime::test_support::block_on(
        crate::parts::load_mounting_hole_definition(),
    )
    .unwrap();
    let runtime = new_native_runtime();
    let mut doc = battery_test_doc();
    doc.mechanical.as_mut().unwrap().mounts.clear();
    runtime.open_project(doc).unwrap();
    let scope = runtime.scope().unwrap();
    let accepted = runtime.model().accepted.unwrap();
    let (mut dom, controller, view, placement_view) = {
        fn app() -> Element {
            let controller = use_placement_draft_controller();
            let transient = use_signal(TransientView::default);
            use_context_provider(|| controller);
            use_context_provider(|| transient);
            crate::mechanical_settings::use_placement_view_provider(controller);
            rsx! {}
        }
        let mut dom = VirtualDom::new(app);
        dom.rebuild_to_vec();
        let ctrl: PlacementDraftController = dom.runtime().consume_context(ScopeId::APP).unwrap();
        let tv: Signal<TransientView> = dom.runtime().consume_context(ScopeId::APP).unwrap();
        let pv: crate::mechanical_settings::PlacementView =
            dom.runtime().consume_context(ScopeId::APP).unwrap();
        (dom, ctrl, tv, pv)
    };
    controller.set_mounting_hole(Some(hole));
    controller
        .enter_from_snapshot(&accepted, &scope, 2, None)
        .unwrap();

    // Toggle Height map ON and step synchronously to completion.
    controller.toggle_battery_height_map();
    let initial = controller.height_map_state();
    assert!(initial.enabled && initial.key.is_some());
    let key_before_move = initial.key.clone().unwrap();
    while controller.step_battery_height_map(16) {}
    let completed = controller.height_map_state();
    assert!(completed.complete && !completed.cells.is_empty());
    let legend = controller
        .height_map_legend_view()
        .expect("legend active when toggled on");
    assert!(legend.enabled && legend.complete && legend.total > 0);

    // can_apply remains completely independent of height-map state.
    dom.render_immediate_to_vec();
    let pv_with_map = placement_view.read().clone().unwrap();
    assert!(pv_with_map.can_apply());
    assert!(pv_with_map.battery_height_map.is_some());

    // Moving battery XY keeps exact same key and reuses GPU buffers across live_frame_for_session.
    let cache = RefCell::new(crate::case_live_preview::PlacementLiveCache::default());
    let frame1 = controller
        .with_session(|s| {
            crate::case_viewport::live_frame_for_session(
                &cache,
                s,
                Some("battery"),
                Some(&completed),
            )
            .0
            .unwrap()
        })
        .unwrap();
    let map_proxy_1 = frame1
        .proxies
        .iter()
        .find(|p| p.id == "live-proxy:battery-height-map")
        .expect("height map proxy emitted");
    assert!(
        !frame1
            .highlights
            .iter()
            .any(|h| h.id == "live-proxy:battery-height-map")
    );
    let rebuilds_after_first = cache.borrow().rebuild_calls;

    controller
        .set_item_position("battery", Vec2 { x: 45.0, y: 28.0 })
        .unwrap();
    controller.sync_battery_height_map();
    let after_move = controller.height_map_state();
    assert_eq!(after_move.key.as_ref(), Some(&key_before_move));
    assert!(Rc::ptr_eq(&after_move.cells, &completed.cells));

    let frame2 = controller
        .with_session(|s| {
            crate::case_viewport::live_frame_for_session(
                &cache,
                s,
                Some("battery"),
                Some(&after_move),
            )
            .0
            .unwrap()
        })
        .unwrap();
    let map_proxy_2 = frame2
        .proxies
        .iter()
        .find(|p| p.id == "live-proxy:battery-height-map")
        .expect("height map proxy reused");
    assert!(Rc::ptr_eq(
        &map_proxy_1.mesh.positions,
        &map_proxy_2.mesh.positions
    ));
    assert_eq!(cache.borrow().rebuild_calls, rebuilds_after_first);

    // Drag pause + slow-frame auto-degrade.
    controller.rotate_battery_by(15.0).unwrap();
    controller.sync_battery_height_map();
    let rotated = controller.height_map_state();
    assert_ne!(rotated.key.as_ref(), Some(&key_before_move));
    assert!(!rotated.complete);
    controller.set_height_map_drag_paused(true);
    let pre_pause_completed = controller.height_map_state().completed;
    assert!(!controller.step_battery_height_map(16));
    assert_eq!(controller.height_map_state().completed, pre_pause_completed);
    controller.record_drag_frame_ms(16.0);
    controller.record_drag_frame_ms(16.0);
    controller.record_drag_frame_ms(16.0);
    controller.set_height_map_drag_paused(false);
    let degraded = controller.height_map_state();
    assert_eq!(degraded.resolution, HeightMapResolution::Degraded);
    assert!(degraded.degraded_notice.is_some());

    // Cancel clears map & resets resolution back to Standard.
    controller.cancel(Some(view), None, None);
    let cancelled = controller.height_map_state();
    assert!(!cancelled.enabled);
    assert_eq!(cancelled.resolution, HeightMapResolution::Standard);
    assert!(cancelled.cells.is_empty());
}

#[test]
fn phase4_battery_section_tracks_pose_keeps_slice_and_camera_independent_and_clears_on_cancel() {
    let hole = boardstudio_web_runtime::test_support::block_on(
        crate::parts::load_mounting_hole_definition(),
    )
    .unwrap();
    let runtime = new_native_runtime();
    let doc = centered_battery_doc();
    runtime.open_project(doc).unwrap();
    let scope = runtime.scope().unwrap();
    let accepted = runtime.model().accepted.unwrap();
    let (_dom, controller, view) = mount_controller_dom();
    controller.set_mounting_hole(Some(hole));

    let initial_pose = [12.0f32, 8.0, 45.0, 0.0, 0.0, 1.0, 1.0];
    let (bridge, commands, _reg) = mock_bridge_with_pose(initial_pose);
    let snapshot = view.read().capture_session(&bridge);
    controller
        .enter_from_snapshot(&accepted, &scope, 2, Some(snapshot))
        .unwrap();
    controller.sync_placement_view(Some(view));

    let entry_slice = view.read().section_z_mm;
    let entry_cmds = commands.borrow().len();
    controller
        .with_session(|s| {
            assert!(s.battery_section.is_some());
            assert!(s.layer_slice_enabled);
            assert!(!s.battery_section_open);
        })
        .unwrap();

    // Closed section emits no cut-plane ribbon proxy.
    let cache = RefCell::new(crate::case_live_preview::PlacementLiveCache::default());
    let closed_frame = controller
        .with_session(|s| {
            crate::case_viewport::live_frame_for_session(&cache, s, Some("battery"), None)
                .0
                .unwrap()
        })
        .unwrap();
    assert!(
        !closed_frame
            .proxies
            .iter()
            .any(|p| p.id == "live-proxy:battery-section-cut")
    );

    // Expanding section emits cut ribbon proxy WITHOUT changing XY slice or camera.
    controller.set_battery_section_open(true);
    controller.sync_placement_view(Some(view));
    assert_eq!(view.read().section_z_mm, entry_slice);
    assert_eq!(commands.borrow().len(), entry_cmds);
    let open_frame = controller
        .with_session(|s| {
            assert!(s.layer_slice_enabled);
            crate::case_viewport::live_frame_for_session(&cache, s, Some("battery"), None)
                .0
                .unwrap()
        })
        .unwrap();
    assert!(
        open_frame
            .proxies
            .iter()
            .any(|p| p.id == "live-proxy:battery-section-cut")
    );
    assert!(
        !open_frame
            .highlights
            .iter()
            .any(|h| h.id == "live-proxy:battery-section-cut")
    );

    // Cancelling placement clears session and restores entry camera & slice cleanly.
    controller.cancel(Some(view), Some(&bridge), None);
    assert!(!controller.is_active());
    assert_eq!(view.read().section_z_mm, None);
    assert_eq!(
        commands.borrow().last(),
        Some(&Viewport3dCommand::SetPose(initial_pose))
    );
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn battery_toolbar_uses_find_a_fit_when_blocked_and_hides_proposal_when_dismissed() {
    use crate::cad_presentation::{
        CasePlacementToolbarControls, CaseTransientView, test_support::contains_rendered_text,
    };
    use crate::workspace::{CaseWorkspaceState, use_case_workspace_state};
    use boardstudio_web_ui_shared::tool_dock::ToolDock;

    fn app() -> Element {
        let runtime = use_context::<Rc<Runtime>>();
        use_case_workspace_state();
        let transient = use_signal(TransientView::default);
        use_context_provider(|| CaseTransientView(transient));
        let _ = crate::case_viewport::use_placement_mode_sync(
            &runtime.scope().unwrap(),
            transient,
            None,
        );
        rsx! { ToolDock { CasePlacementToolbarControls {} } }
    }

    let runtime = new_native_runtime();
    let doc = centered_battery_doc();
    runtime.open_project(doc).unwrap();
    let mut dom = VirtualDom::new(app);
    dom.provide_root_context(runtime.clone());
    dom.rebuild_to_vec();
    let flush = |dom: &mut VirtualDom| {
        for _ in 0..4 {
            crate::case_viewport::tests::run_queued_tasks(dom);
            dom.render_immediate_to_vec();
        }
    };
    flush(&mut dom);
    let controller: PlacementDraftController = dom.runtime().consume_context(ScopeId::APP).unwrap();
    let mut edit = dom
        .runtime()
        .consume_context::<CaseWorkspaceState>(ScopeId::APP)
        .unwrap()
        .edit_mode();
    edit.set(Some(2));
    flush(&mut dom);
    assert!(contains_rendered_text(&dom, "Find thinner placement"));

    // Move battery onto mount m1 at (20, 20) -> blocked state switches toolbar copy to "Find a fit".
    controller
        .set_item_position("battery", Vec2 { x: 20.0, y: 20.0 })
        .unwrap();
    flush(&mut dom);
    assert!(contains_rendered_text(&dom, "Find a fit"));
}

#[test]
fn completed_map_peer_drag_pauses_rebuild_until_release_and_raf_probe_degrades() {
    use boardstudio_core_mechanical::mechanical::battery_height_map::HeightMapResolution;

    let hole = boardstudio_web_runtime::test_support::block_on(
        crate::parts::load_mounting_hole_definition(),
    )
    .unwrap();
    let runtime = new_native_runtime();
    let doc = centered_battery_doc();
    runtime.open_project(doc).unwrap();
    let scope = runtime.scope().unwrap();
    let accepted = runtime.model().accepted.unwrap();
    let (_dom, controller, view) = mount_controller_dom();
    controller.set_mounting_hole(Some(hole));
    controller
        .enter_from_snapshot(&accepted, &scope, 2, None)
        .unwrap();
    controller.sync_placement_view(Some(view));

    controller.toggle_battery_height_map();
    while controller.step_battery_height_map(32) {}
    let completed = controller.height_map_state();
    assert!(completed.complete);
    let completed_key = completed.key.clone().expect("completed key");

    // Dragging a peer after map completion invalidates the key, clears the map,
    // marks paused_for_drag, and defers rebuilding until pointer release.
    controller.set_height_map_drag_paused(true);
    let runner_rc = controller.height_map_runner_rc().expect("runner");
    assert!(runner_rc.borrow().drag_active);

    let (mount_item, mount_collection) = controller
        .with_session(|s| {
            s.draft.candidates.iter().find_map(|c| match &c.item {
                PlacementItem::Mount { mount, collection } => Some((mount.clone(), *collection)),
                _ => None,
            })
        })
        .flatten()
        .expect("mount present");
    controller
        .set_mount_position(
            &mount_item.id,
            mount_collection,
            Vec2 {
                x: mount_item.at.x + 2.0,
                y: mount_item.at.y,
            },
        )
        .unwrap();
    controller.sync_battery_height_map();
    let mid_drag = controller.height_map_state();
    assert!(mid_drag.paused_for_drag);
    assert!(mid_drag.key.is_none());
    assert!(!mid_drag.complete);
    assert!(!runner_rc.borrow().has_pending_work());

    controller.set_height_map_drag_paused(false);
    let resumed = controller.height_map_state();
    assert!(!resumed.paused_for_drag);
    assert!(resumed.key.is_some());
    assert_ne!(resumed.key.as_ref(), Some(&completed_key));

    // Interleaved fast synchronous drag handlers + slow post-render RAF probes (with
    // the final late RAF callback arriving AFTER pointer release) must track independent
    // streaks, auto-degrade Standard -> Degraded, restart immediately, and complete.
    controller.set_height_map_drag_paused(true);
    for step in 0..2 {
        controller.record_drag_frame_ms(5.0);
        let expected_gen = {
            let mut r = runner_rc.borrow_mut();
            r.drag_probe_pending = true;
            r.generation
        };
        controller.run_drag_frame_probe_callback(
            runner_rc.clone(),
            expected_gen,
            100.0 * (step + 1) as f64,
            100.0 * (step + 1) as f64 + 26.0,
        );
    }
    assert_eq!(
        controller.height_map_state().resolution,
        HeightMapResolution::Standard
    );
    // Third fast sync handler happens during drag, then user releases pointer before late RAF arrives.
    controller.record_drag_frame_ms(5.0);
    let late_expected_gen = {
        let mut r = runner_rc.borrow_mut();
        r.drag_probe_pending = true;
        r.generation
    };
    controller.set_height_map_drag_paused(false);
    controller.run_drag_frame_probe_callback(runner_rc.clone(), late_expected_gen, 300.0, 326.0);

    let restarted = controller.height_map_state();
    assert_eq!(restarted.resolution, HeightMapResolution::Degraded);
    assert!(restarted.degraded_notice.is_some());
    assert!(restarted.key.is_some());
    assert!(!restarted.paused_for_drag);
    assert!(runner_rc.borrow().has_pending_work());

    while controller.step_battery_height_map(32) {}
    let finished = controller.height_map_state();
    assert!(finished.complete);
    assert!(!finished.cells.is_empty());
}

#[test]
fn pending_height_map_and_probe_callbacks_safely_ignore_disposed_scope() {
    let hole = boardstudio_web_runtime::test_support::block_on(
        crate::parts::load_mounting_hole_definition(),
    )
    .unwrap();
    let runtime = new_native_runtime();
    let doc = centered_battery_doc();
    runtime.open_project(doc).unwrap();
    let scope = runtime.scope().unwrap();
    let accepted = runtime.model().accepted.unwrap();
    let (dom, controller, view) = mount_controller_dom();
    controller.set_mounting_hole(Some(hole));
    controller
        .enter_from_snapshot(&accepted, &scope, 2, None)
        .unwrap();
    controller.sync_placement_view(Some(view));
    controller.toggle_battery_height_map();

    let runner_rc = controller.height_map_runner_rc().expect("runner");
    let pre_drop_gen = runner_rc.borrow().generation;
    assert!(runner_rc.borrow().has_pending_work());

    // Simulate project close / controller owner teardown while frame callbacks remain queued.
    drop(dom);
    let post_drop_gen = runner_rc.borrow().generation;
    assert_ne!(
        post_drop_gen, pre_drop_gen,
        "use_drop must advance generation on controller unmount"
    );
    assert!(!runner_rc.borrow().has_pending_work());

    // Exercise both stale-gen and worst-case forced-matching-gen invocation against disposed signal.
    controller.run_height_map_frame_callback(runner_rc.clone(), pre_drop_gen);
    controller.run_height_map_frame_callback(runner_rc.clone(), post_drop_gen);
    controller.run_drag_frame_probe_callback(runner_rc.clone(), pre_drop_gen, 0.0, 30.0);
    controller.run_drag_frame_probe_callback(runner_rc, post_drop_gen, 0.0, 30.0);
}

#[test]
fn external_revision_stale_clears_vertical_section_and_suppresses_cut_ribbon() {
    let hole = boardstudio_web_runtime::test_support::block_on(
        crate::parts::load_mounting_hole_definition(),
    )
    .unwrap();
    let runtime = new_native_runtime();
    let doc = centered_battery_doc();
    runtime.open_project(doc).unwrap();
    let scope = runtime.scope().unwrap();
    runtime
        .commit_with("bump wall for undo", |accepted| {
            let mut next = (*accepted.document).clone();
            next.mechanical.as_mut().unwrap().wall_thickness += 0.5;
            Resolution::submit(
                vec!["board".into()],
                EditOperation::ReplaceDocument {
                    document: Box::new(next),
                },
            )
        })
        .unwrap();
    let accepted = runtime.model().accepted.unwrap();
    let (_dom, controller, view) = mount_controller_dom();
    controller.set_mounting_hole(Some(hole));
    controller
        .enter_from_snapshot(&accepted, &scope, 2, None)
        .unwrap();
    controller.sync_placement_view(Some(view));
    controller.set_battery_section_open(true);
    controller.toggle_battery_height_map();

    let cache = RefCell::new(crate::case_live_preview::PlacementLiveCache::default());
    let fresh_hm = controller.height_map_state();
    let fresh_frame = controller
        .with_session(|s| {
            crate::case_viewport::live_frame_for_session(
                &cache,
                s,
                Some("battery"),
                Some(&fresh_hm),
            )
            .0
            .unwrap()
        })
        .unwrap();
    assert!(
        fresh_frame
            .proxies
            .iter()
            .any(|p| p.id == "live-proxy:battery-section-cut")
    );

    // External Undo reverts revision -> draft becomes stale, clearing section & cut ribbon.
    let after_undo = runtime.undo().unwrap();
    let reason = controller.check_freshness(&after_undo, &scope);
    assert!(reason.is_some());

    let stale_hm = controller.height_map_state();
    assert!(!stale_hm.enabled);
    let stale_frame = controller
        .with_session(|s| {
            assert!(s.stale.is_some());
            assert!(s.battery_section.is_none());
            assert!(!s.battery_section_open);
            crate::case_viewport::live_frame_for_session(
                &cache,
                s,
                Some("battery"),
                Some(&stale_hm),
            )
            .0
            .unwrap()
        })
        .unwrap();
    assert!(
        !stale_frame
            .proxies
            .iter()
            .any(|p| p.id.starts_with("live-proxy:battery-"))
    );
}

#[test]
fn non_degrading_raf_drag_probes_do_not_dirty_height_map_signal_and_degraded_skips_probe() {
    use boardstudio_core_mechanical::mechanical::battery_height_map::HeightMapResolution;
    use std::cell::Cell;

    #[derive(Clone)]
    struct RenderCounter(Rc<Cell<usize>>);
    impl PartialEq for RenderCounter {
        fn eq(&self, other: &Self) -> bool {
            Rc::ptr_eq(&self.0, &other.0)
        }
    }

    #[component]
    fn HeightMapSubscriber(counter: RenderCounter) -> Element {
        let controller = use_context::<PlacementDraftController>();
        let _state = controller.height_map_state();
        counter.0.set(counter.0.get() + 1);
        rsx! {}
    }

    let renders = Rc::new(Cell::new(0));
    fn app() -> Element {
        let controller = use_placement_draft_controller();
        let transient = use_signal(TransientView::default);
        let counter = use_context::<RenderCounter>();
        use_context_provider(|| controller);
        use_context_provider(|| transient);
        rsx! {
            HeightMapSubscriber { counter }
        }
    }

    let mut dom = VirtualDom::new(app);
    dom.provide_root_context(RenderCounter(renders.clone()));
    dom.rebuild_to_vec();

    let controller: PlacementDraftController = dom.runtime().consume_context(ScopeId::APP).unwrap();
    let view: Signal<TransientView> = dom.runtime().consume_context(ScopeId::APP).unwrap();
    let hole = boardstudio_web_runtime::test_support::block_on(
        crate::parts::load_mounting_hole_definition(),
    )
    .unwrap();
    let runtime = new_native_runtime();
    let doc = centered_battery_doc();
    runtime.open_project(doc).unwrap();
    let scope = runtime.scope().unwrap();
    let accepted = runtime.model().accepted.unwrap();

    controller.set_mounting_hole(Some(hole));
    controller
        .enter_from_snapshot(&accepted, &scope, 2, None)
        .unwrap();
    controller.sync_placement_view(Some(view));
    controller.toggle_battery_height_map();
    while controller.step_battery_height_map(32) {}
    dom.render_immediate_to_vec();

    let runner_rc = controller.height_map_runner_rc().expect("runner");
    let baseline_renders = renders.get();

    // Fast probes and sub-streak slow probes must not write `height_map` or re-render subscribers.
    for elapsed_ms in [5.0, 26.0, 26.0, 8.0, 26.0, 26.0] {
        controller.schedule_drag_frame_probe(100.0);
        let expected_gen = {
            let runner = runner_rc.borrow();
            assert!(runner.drag_probe_pending);
            runner.generation
        };
        controller.run_drag_frame_probe_callback(
            runner_rc.clone(),
            expected_gen,
            100.0,
            100.0 + elapsed_ms,
        );
        dom.render_immediate_to_vec();
        assert_eq!(
            renders.get(),
            baseline_renders,
            "non-degrading RAF drag probe at {elapsed_ms} ms dirtied height_map signal"
        );
        assert_eq!(runner_rc.borrow().resolution, HeightMapResolution::Standard);
    }

    // Three consecutive slow RAF probes trigger degradation and update the signal once.
    for _ in 0..3 {
        controller.schedule_drag_frame_probe(200.0);
        let expected_gen = runner_rc.borrow().generation;
        controller.run_drag_frame_probe_callback(runner_rc.clone(), expected_gen, 200.0, 226.0);
    }
    dom.render_immediate_to_vec();
    assert_eq!(runner_rc.borrow().resolution, HeightMapResolution::Degraded);
    assert!(
        renders.get() > baseline_renders,
        "confirm subscriber reacts when height_map genuinely degrades"
    );

    // Once degraded, further drag probes and sync-frame recordings are no-ops.
    let post_degrade_renders = renders.get();
    controller.record_drag_frame_ms(50.0);
    controller.schedule_drag_frame_probe(300.0);
    assert!(!runner_rc.borrow().drag_probe_pending);
    dom.render_immediate_to_vec();
    assert_eq!(renders.get(), post_degrade_renders);
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn mount_moved_into_cnc_pocket_annulus_blocks_commit_and_apply() {
    use boardstudio_core_mechanical::mechanical::profiles::default_layer_process;
    use boardstudio_model::model::{ManufacturingProcessProfile, PlateMethod};

    let mut doc = centered_battery_doc();
    {
        let mech = doc.mechanical.as_mut().unwrap();
        mech.exterior_profile.typing_angle_deg = 0.0;
        mech.method = PlateMethod::Cnc;
        mech.bottom_thickness = 3.0;
        mech.clearance = 0.3;
        let mut proc = default_layer_process("bottom", PlateMethod::Cnc, 3.0);
        proc.profile = Some(ManufacturingProcessProfile::JlcCncMetal);
        proc.material = ManufacturingProcessProfile::JlcCncMetal.material_options()[0].into();
        mech.part_processes = Some(vec![proc]);
        mech.mounts = vec![Mount {
            id: "m1".into(),
            kind: MountKind::Boss,
            at: Vec2 { x: 20.0, y: 20.0 },
            hole_diameter: 2.0,
            boss_diameter: Some(4.4),
            height: Some(2.0),
        }];
        mech.closure_mounts = None;
        let bat = mech.battery.as_mut().unwrap();
        bat.size.z = 6.0;
        bat.recess_in_floor = true;
    }

    let runtime = new_native_runtime();
    runtime.open_project(doc).unwrap();
    let scope = runtime.scope().unwrap();
    let accepted = runtime.model().accepted.unwrap();
    let initial_rev = accepted.document.revision;

    let (_dom, controller, view) = mount_controller_dom();
    let hole = boardstudio_web_runtime::test_support::block_on(
        crate::parts::load_mounting_hole_definition(),
    )
    .unwrap();
    controller.set_mounting_hole(Some(hole));

    // 1. Instant drag of ONLY the mount into CNC annulus blocks commit and leaves revision unchanged.
    controller
        .begin_instant(&accepted, &scope, "m1", Some(view), None)
        .expect("begin instant mount drag");
    controller
        .set_item_position("m1", Vec2 { x: 50.0, y: 43.7 })
        .expect("stage mount in CNC pocket annulus");
    let instant_err = controller
        .commit_instant(&runtime, Some(view), None)
        .expect_err("mount in CNC pocket annulus must block instant commit");
    assert!(
        instant_err.to_ascii_lowercase().contains("battery pocket"),
        "{instant_err}"
    );
    assert_eq!(
        runtime.model().accepted.as_ref().unwrap().document.revision,
        initial_rev
    );

    // 2. Deferred PlacementSession: mount-only move into CNC annulus blocks Apply even with untouched battery.
    controller
        .enter_from_snapshot(&accepted, &scope, 1, None)
        .expect("enter deferred session");
    controller
        .set_item_position("m1", Vec2 { x: 50.0, y: 43.7 })
        .expect("move mount into CNC pocket annulus");
    controller
        .with_session(|s| {
            let reason = s
                .commit_block_reason()
                .expect("mount in CNC annulus must block deferred commit");
            assert!(
                reason.to_ascii_lowercase().contains("battery pocket"),
                "{reason}"
            );
        })
        .unwrap();
    let apply_err = controller
        .apply(&runtime, Some(view), None, None)
        .expect_err("Apply must reject mount in CNC pocket annulus");
    assert!(
        apply_err.to_ascii_lowercase().contains("battery pocket"),
        "{apply_err}"
    );
    assert_eq!(
        runtime.model().accepted.as_ref().unwrap().document.revision,
        initial_rev
    );

    // 3. Moving the mount outside the CNC pocket clears commit_block_reason and allows Apply.
    controller
        .set_item_position("m1", Vec2 { x: 50.0, y: 44.1 })
        .expect("move mount outside CNC pocket");
    controller
        .with_session(|s| assert_eq!(s.commit_block_reason(), None))
        .unwrap();
    controller
        .apply(&runtime, Some(view), None, None)
        .expect("mount clear of CNC pocket must Apply");
    assert!(runtime.model().accepted.as_ref().unwrap().document.revision > initial_rev);
}
