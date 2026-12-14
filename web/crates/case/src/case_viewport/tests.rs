use super::*;
use crate::case_generation_lifecycle::CaseSceneFidelity;
use crate::runtime::CollisionCheckInput;
use boardstudio_application::SnapshotToken;
use boardstudio_model::model::Vec2;
use boardstudio_web_runtime::captured_case::resolved_mechanical_cached;
use boardstudio_web_runtime::test_support::{TestDoc, default_mech_config, new_native_runtime};
use dioxus::core::{ScopeId, VirtualDom};
use std::cell::Cell;

#[derive(Default)]
struct Scenes {
    live_preview: Cell<bool>,
    allow_draft_over_stale: Cell<bool>,
    displayed: RefCell<Option<Rc<CadScene>>>,
    exact: RefCell<Option<Rc<CadScene>>>,
}

fn scene_host() -> Element {
    let runtime = use_context::<Rc<Runtime>>();
    let scenes = use_context::<Rc<Scenes>>();
    let scope = runtime.scope().unwrap();
    let snapshot = runtime.model().accepted.unwrap();
    let owner = ScopedOwner::capture(&snapshot, scope.clone());
    // Natively the runtime stands in for the worker, meshes included.
    let (assembly, _) = runtime
        .resolve_accepted_mechanical_settings(snapshot, scope.clone())
        .unwrap();
    let (displayed, exact) = use_case_scenes(
        &runtime,
        Some(&scope),
        runtime.cad_scene(),
        scenes.live_preview.get(),
        scenes.allow_draft_over_stale.get(),
        Some((&owner, &assembly)),
    );
    *scenes.displayed.borrow_mut() = displayed;
    *scenes.exact.borrow_mut() = exact;
    rsx! {}
}

/// Poll the runtime's queued tasks once, as the browser's microtask queue would.
pub(super) fn run_queued_tasks(dom: &mut VirtualDom) {
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    let mut work = std::pin::pin!(dom.wait_for_work());
    let _ = std::future::Future::poll(work.as_mut(), &mut cx);
}

fn overlay_test_scene(token: u64, revision: u64, fidelity: CaseSceneFidelity) -> Rc<CadScene> {
    use boardstudio_application::{AcceptedSnapshot, SessionEpoch};
    use boardstudio_model::model::{PreparedCaseAssemblyIR, ProjectDoc};
    use boardstudio_web_runtime::test_support::empty_scene;
    use std::sync::Arc;
    let scope = Scope {
        session_epoch: SessionEpoch(1),
        scope_epoch: 0,
        document_id: "doc".into(),
        board_id: "main".into(),
        instance_id: None,
    };
    let mut document = ProjectDoc::empty("doc", "Doc");
    document.revision = revision;
    let snapshot = AcceptedSnapshot {
        token: SnapshotToken(token),
        session_epoch: SessionEpoch(1),
        document: Arc::new(document),
        scene: empty_scene(revision),
    };
    Rc::new(CadScene {
        scope,
        token: snapshot.token,
        snapshot,
        result: Default::default(),
        prepared: Rc::new(PreparedCaseAssemblyIR {
            revision,
            bodies: Vec::new(),
        }),
        physical_fingerprint: None,
        mechanical: None,
        fidelity,
        contours: Rc::from([]),
    })
}

#[test]
fn parametric_overlay_supersede_gates_on_scrub_and_token() {
    use crate::case_generation_lifecycle::CaseSceneFidelity;
    // (a) Active scrub on a warm Exact scene displays the overlay.
    let exact = overlay_test_scene(7, 3, CaseSceneFidelity::Exact);
    let overlay = overlay_test_scene(7, 3, CaseSceneFidelity::FastPreview);
    assert!(!is_overlay_superseded(Some(&exact), &overlay, true));
    // (b) Post-commit rekeyed overlay with new token stays displayed
    // while the old Exact scene is still present.
    let rekeyed = overlay_test_scene(8, 4, CaseSceneFidelity::FastPreview);
    assert!(!is_overlay_superseded(Some(&exact), &rekeyed, false));
    // (c) Once the new revision's Exact scene arrives with matching
    // token and no active scrub, the overlay yields cleanly.
    let new_exact = overlay_test_scene(8, 4, CaseSceneFidelity::Exact);
    assert!(is_overlay_superseded(Some(&new_exact), &rekeyed, false));
    // No settled scene never supersedes.
    assert!(!is_overlay_superseded(None, &rekeyed, false));
}

#[test]
fn draft_scene_is_built_once_per_input_change() {
    let runtime = new_native_runtime();
    let document = TestDoc::new("case-draft-single-build")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 80., y: 60. })
        .with(|doc| doc.mechanical = Some(default_mech_config("board")))
        .build();
    runtime.open_project(document).unwrap();
    let scenes = Rc::new(Scenes::default());
    let mut dom = VirtualDom::new(scene_host);
    dom.provide_root_context(runtime.clone());
    dom.provide_root_context(scenes.clone());
    dom.rebuild_to_vec();
    assert!(
        scenes.displayed.borrow().is_none(),
        "no draft without live preview"
    );

    scenes.live_preview.set(true);
    dom.mark_dirty(ScopeId::APP);
    dom.render_immediate_to_vec();
    let draft = scenes
        .displayed
        .borrow()
        .clone()
        .expect("live preview builds a draft");

    // Dioxus recomputes a dirtied memo on read and again on its update task.
    // The second pass must hand back the same scene, not a fresh `Rc` that
    // re-projects the viewport for an identical draft.
    run_queued_tasks(&mut dom);
    dom.render_immediate_to_vec();
    assert!(Rc::ptr_eq(
        scenes.displayed.borrow().as_ref().unwrap(),
        &draft
    ));
}

#[test]
fn draft_is_display_only_and_current_exact_scene_replaces_it() {
    use boardstudio_model::model::{HardwareConfiguration, PhysicalBoardInstance};

    let runtime = new_native_runtime();
    let document = TestDoc::new("case-draft-isolation")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 80., y: 60. })
        .with(|doc| {
            doc.mechanical = Some(default_mech_config("board"));
            doc.hardware = Some(HardwareConfiguration {
                instances: vec![PhysicalBoardInstance {
                    id: "left".into(),
                    name: "Left".into(),
                    board_id: "board".into(),
                    half: "left".into(),
                    role: String::new(),
                    flipped: false,
                    controller_part_id: None,
                    mechanical: Some(default_mech_config("board")),
                    mechanical_disabled: false,
                    construction_ownership: Default::default(),
                    mechanical_identity_reservation: None,
                }],
                ..Default::default()
            });
        })
        .build();
    runtime.open_project(document).unwrap();
    let scenes = Rc::new(Scenes::default());
    scenes.live_preview.set(true);
    let mut dom = VirtualDom::new(scene_host);
    dom.provide_root_context(runtime.clone());
    dom.provide_root_context(scenes.clone());
    dom.rebuild_to_vec();

    let draft = scenes
        .displayed
        .borrow()
        .clone()
        .expect("live preview builds a draft");
    assert!(draft.is_fast_preview());
    assert!(
        scenes.exact.borrow().is_none(),
        "handles and collisions have no source"
    );
    assert!(crate::case_handles::project_handles(&draft, true, None).is_empty());
    assert!(!runtime.collision_check_ready(&CollisionCheckInput::new(draft.clone(), None, None)));
    assert!(runtime.cad_scene().is_none());
    let mut rerender = || {
        dom.mark_dirty(ScopeId::APP);
        dom.render_immediate_to_vec();
        scenes.displayed.borrow().clone().unwrap()
    };
    assert!(Rc::ptr_eq(&rerender(), &draft));

    let mut previous = (*draft).clone();
    previous.fidelity = CaseSceneFidelity::Exact;
    previous.token = SnapshotToken(previous.token.0 - 1);
    previous.snapshot.token = previous.token;
    let previous = Rc::new(previous);
    runtime.set_cad_scene_test(Some(previous.clone()));
    assert!(Rc::ptr_eq(&rerender(), &previous));
    assert!(scenes.exact.borrow().is_none());
    assert!(Rc::ptr_eq(&runtime.cad_scene().unwrap(), &previous));

    scenes.live_preview.set(false);
    assert!(Rc::ptr_eq(&rerender(), &previous));
    assert!(scenes.exact.borrow().is_none());
    scenes.live_preview.set(true);
    assert!(Rc::ptr_eq(&rerender(), &previous));

    // When the next edit settles as blocked or failed, live preview falls back
    // to the draft for the new snapshot instead of keeping stale geometry.
    scenes.allow_draft_over_stale.set(true);
    let fallback_draft = rerender();
    assert!(fallback_draft.is_fast_preview());
    assert!(scenes.exact.borrow().is_none());
    scenes.allow_draft_over_stale.set(false);

    let exact = Rc::new(CadScene {
        fidelity: CaseSceneFidelity::Exact,
        ..(*draft).clone()
    });
    runtime.set_cad_scene_test(Some(exact.clone()));
    assert!(Rc::ptr_eq(&rerender(), &exact));
    assert!(Rc::ptr_eq(scenes.exact.borrow().as_ref().unwrap(), &exact));
    assert!(runtime.collision_check_ready(&CollisionCheckInput::new(exact.clone(), None, None)));

    runtime
        .navigate("board".into(), Some("left".into()))
        .unwrap();
    let instance_scene = rerender();
    assert!(instance_scene.is_fast_preview());
    assert_eq!(instance_scene.scope.instance_id.as_deref(), Some("left"));
    assert!(scenes.exact.borrow().is_none());

    runtime.navigate("board".into(), None).unwrap();
    let rebound = rerender();
    assert!(rebound.is_exact());
    assert!(rebound.scope.instance_id.is_none());
    assert_ne!(rebound.scope.scope_epoch, exact.scope.scope_epoch);
    assert!(Rc::ptr_eq(&rebound.prepared, &exact.prepared));
}

#[test]
fn companion_half_is_served_from_worker_meshes_without_a_page_resolve() {
    use boardstudio_core_mechanical::mechanical::ClosureProposalCache;
    use boardstudio_web_host::accepted_mechanical::preview_bodies_packet;
    use boardstudio_web_runtime::captured_case::{
        captured_case_inputs_cached, mechanical_request, publish_mechanical_resolution,
        publish_preview_packet, try_resolved_mechanical_cached,
    };

    let runtime = new_native_runtime();
    let document = TestDoc::new("case-companion-preview")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 80., y: 60. })
        .with(|doc| doc.mechanical = Some(default_mech_config("board")))
        .build();
    runtime.open_project(document).unwrap();
    let accepted = runtime.model().accepted.unwrap();
    let scope = runtime.scope().unwrap();
    assert!(runtime.case_fast_preview(&scope).is_none());
    assert!(
        try_resolved_mechanical_cached(&accepted, &scope).is_none(),
        "reading the preview never resolves on the page"
    );

    // The worker's side of the request.
    let captured = captured_case_inputs_cached(&accepted, &scope).unwrap();
    let resolution = mechanical_request(&accepted, &scope, &captured)
        .unwrap()
        .resolve_frame(&mut ClosureProposalCache::default())
        .unwrap();
    let packet = preview_bodies_packet(&resolution.assembly).unwrap();
    let (assembly, _) = publish_mechanical_resolution(&accepted, &scope, resolution).unwrap();

    // An empty packet (a body the mesher rejected) publishes no scene.
    publish_preview_packet(&accepted, &scope, &[]).unwrap();
    assert!(runtime.case_fast_preview(&scope).is_none());

    publish_preview_packet(&accepted, &scope, &packet).unwrap();
    let scene = runtime.case_fast_preview(&scope).unwrap();
    assert!(scene.is_fast_preview() && !scene.is_exact());
    assert_eq!(scene.result.bodies.len(), assembly.case.bodies.len());
    assert!(!scene.contours.is_empty());
    assert!(runtime.cad_scene().is_none(), "never retained as output");
}

#[test]
fn placement_drag_updates_draft_in_place_without_committing_on_pointerup() {
    use crate::case_handles::{ViewerHandle, ViewerHandleTarget};
    use crate::shared_viewer::{HandleGesturePhase, Viewport3dQueries};
    use boardstudio_core_mechanical::mechanical::change::MountCollection as Collection;
    use boardstudio_model::model::{Mount, MountKind};

    let runtime = new_native_runtime();
    let mut mech = default_mech_config("board");
    mech.mounts = vec![Mount {
        id: "m1".into(),
        kind: MountKind::Boss,
        at: Vec2 { x: 20.0, y: 20.0 },
        hole_diameter: 2.2,
        boss_diameter: Some(4.5),
        height: Some(3.0),
    }];
    let document = TestDoc::new("case-placement-drag")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 80.0, y: 60.0 })
        .with(|doc| doc.mechanical = Some(mech))
        .build();
    runtime.open_project(document).unwrap();
    let scope = runtime.scope().unwrap();
    let accepted = runtime.model().accepted.unwrap();
    let initial_rev = accepted.document.revision;
    let (assembly, _) = resolved_mechanical_cached(&accepted, &scope).expect("resolved mechanical");
    let scene = Rc::new(CadScene {
        scope: scope.clone(),
        token: accepted.token,
        snapshot: accepted.clone(),
        result: Default::default(),
        prepared: Rc::new(boardstudio_model::model::PreparedCaseAssemblyIR {
            revision: accepted.document.revision,
            bodies: vec![],
        }),
        physical_fingerprint: None,
        mechanical: Some(Rc::new((*assembly).clone())),
        fidelity: CaseSceneFidelity::Exact,
        contours: Rc::from([]),
    });

    type Bag = (
        PlacementDraftController,
        Signal<TransientView>,
        Signal<Option<String>>,
        Signal<Option<Vec<ViewerHandle>>>,
        CaseSelection,
        Viewport3dControlBridge,
        u64,
    );
    fn app() -> Element {
        let slot = use_context::<Rc<RefCell<Option<Bag>>>>();
        let controller = use_placement_draft_controller();
        let transient = use_signal(TransientView::default);
        let gesture_msg = use_signal(|| None::<String>);
        let handle_preview = use_signal(|| None::<Vec<ViewerHandle>>);
        let selection = CaseSelection {
            layer: use_signal(|| None),
            display: use_signal(std::collections::BTreeMap::new),
        };
        let bridge = Viewport3dControlBridge::default();
        let reg = bridge.register_viewport(Viewport3dQueries {
            dispatch: Rc::new(|_| {}),
            project_points: Rc::new(|_| Vec::new()),
            canvas_css_size: Rc::new(|| (800.0, 600.0)),
            pick_at_client: Rc::new(|_, _| None),
            point_on_plane_at_client: Rc::new(|_, _, _| None),
            camera_pose: Rc::new(|| Some([0.0, 0.0, 40.0, 0.0, 0.0, 1.0, 1.0])),
        });
        *slot.borrow_mut() = Some((
            controller,
            transient,
            gesture_msg,
            handle_preview,
            selection,
            bridge,
            reg,
        ));
        rsx! {}
    }

    let bag_slot: Rc<RefCell<Option<Bag>>> = Rc::new(RefCell::new(None));
    let mut dom = VirtualDom::new(app);
    dom.provide_root_context(bag_slot.clone());
    dom.rebuild_to_vec();

    let (controller, transient_sig, gesture_msg, handle_preview, selection, bridge, _reg) =
        bag_slot.borrow().as_ref().unwrap().clone();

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

    let handles = vec![ViewerHandle {
        id: "case-mount:suspension/m1".into(),
        x: 20.0,
        y: 20.0,
        z: 1.0,
        tangent_x: 1.0,
        tangent_y: 0.0,
        normal_x: 0.0,
        normal_y: 1.0,
        length: 7.5,
        invalid: false,
        target: ViewerHandleTarget::Mount {
            owner: Collection::Suspension,
            mount_id: "m1".into(),
        },
    }];
    let gesture = Rc::new(RefCell::new(CaseDrag::default()));
    let identity = ViewerIdentity {
        scope: scope.clone(),
        snapshot_token: accepted.token,
        revision: accepted.document.revision,
        renderer_sequence: 1,
    };
    let make_ctx = || CaseGestureContext {
        scene: &scene,
        identity: &identity,
        settings: None,
        handles: &handles,
        gesture: &gesture,
        preview: handle_preview,
        message: gesture_msg,
        selection,
        runtime: &runtime,
        live_preview: true,
        placement: controller,
        transient: None,
        bridge: None,
    };

    handle_case_gesture(
        make_ctx(),
        HandleGesturePhase::Start,
        "case-mount:suspension/m1",
        Some([20.0, 20.0, 0.0]),
    );
    assert_eq!(controller.selected_id().as_deref(), Some("m1"));
    handle_case_gesture(
        make_ctx(),
        HandleGesturePhase::Move,
        "case-mount:suspension/m1",
        Some([34.5, 22.0, 0.0]),
    );
    handle_case_gesture(
        make_ctx(),
        HandleGesturePhase::End,
        "case-mount:suspension/m1",
        Some([35.0, 22.0, 0.0]),
    );
    // Must update draft in-place without committing to Runtime!
    let m1_after_end = controller.candidate("m1").unwrap();
    assert!((m1_after_end.item.at().x - 35.0).abs() < 1e-6);
    assert!((m1_after_end.item.at().y - 22.0).abs() < 1e-6);
    assert!(controller.is_active());
    assert_eq!(
        runtime.model().accepted.as_ref().unwrap().document.revision,
        initial_rev
    );

    // Start -> Move -> Cancel restores only the dragged item inside the open session.
    handle_case_gesture(
        make_ctx(),
        HandleGesturePhase::Start,
        "case-mount:suspension/m1",
        Some([35.0, 22.0, 0.0]),
    );
    handle_case_gesture(
        make_ctx(),
        HandleGesturePhase::Move,
        "case-mount:suspension/m1",
        Some([42.0, 28.0, 0.0]),
    );
    assert!((controller.candidate("m1").unwrap().item.at().x - 42.0).abs() < 1e-6);
    handle_case_gesture(
        make_ctx(),
        HandleGesturePhase::Cancel,
        "case-mount:suspension/m1",
        None,
    );
    assert!(controller.is_active());
    assert!((controller.candidate("m1").unwrap().item.at().x - 35.0).abs() < 1e-6);
    assert!((controller.candidate("m1").unwrap().item.at().y - 22.0).abs() < 1e-6);
}

#[test]
fn magnetic_rail_pointer_drag_updates_draft_on_track_and_cancel_restores() {
    use crate::case_handles::ViewerHandleTarget;
    use crate::shared_viewer::{HandleGesturePhase, Viewport3dQueries};
    use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::PlacementItem;
    use boardstudio_model::model::{
        CaseClosureSpec, EnclosureArchitecture, GasketCarrier, GasketCompressionSpec, GasketStyle,
        PlateMode,
    };

    let runtime = new_native_runtime();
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
    let document = TestDoc::new("case-rail-drag")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 120.0, y: 80.0 })
        .with(|doc| doc.mechanical = Some(mech))
        .build();
    runtime.open_project(document).unwrap();
    let scope = runtime.scope().unwrap();
    let accepted = runtime.model().accepted.unwrap();
    let initial_rev = accepted.document.revision;
    let (assembly, _) = resolved_mechanical_cached(&accepted, &scope).expect("resolved mechanical");
    let scene = Rc::new(CadScene {
        scope: scope.clone(),
        token: accepted.token,
        snapshot: accepted.clone(),
        result: Default::default(),
        prepared: Rc::new(boardstudio_model::model::PreparedCaseAssemblyIR {
            revision: accepted.document.revision,
            bodies: vec![],
        }),
        physical_fingerprint: None,
        mechanical: Some(Rc::new((*assembly).clone())),
        fidelity: CaseSceneFidelity::Exact,
        contours: Rc::from([]),
    });

    type Bag = (
        PlacementDraftController,
        Signal<TransientView>,
        Signal<Option<String>>,
        Signal<Option<Vec<ViewerHandle>>>,
        CaseSelection,
        Viewport3dControlBridge,
        u64,
    );
    fn app() -> Element {
        let slot = use_context::<Rc<RefCell<Option<Bag>>>>();
        let controller = use_placement_draft_controller();
        let transient = use_signal(TransientView::default);
        let gesture_msg = use_signal(|| None::<String>);
        let handle_preview = use_signal(|| None::<Vec<ViewerHandle>>);
        let selection = CaseSelection {
            layer: use_signal(|| None),
            display: use_signal(std::collections::BTreeMap::new),
        };
        let bridge = Viewport3dControlBridge::default();
        let reg = bridge.register_viewport(Viewport3dQueries {
            dispatch: Rc::new(|_| {}),
            project_points: Rc::new(|_| Vec::new()),
            canvas_css_size: Rc::new(|| (800.0, 600.0)),
            pick_at_client: Rc::new(|_, _| None),
            point_on_plane_at_client: Rc::new(|_, _, _| None),
            camera_pose: Rc::new(|| Some([0.0, 0.0, 40.0, 0.0, 0.0, 1.0, 1.0])),
        });
        *slot.borrow_mut() = Some((
            controller,
            transient,
            gesture_msg,
            handle_preview,
            selection,
            bridge,
            reg,
        ));
        rsx! {}
    }

    let bag_slot: Rc<RefCell<Option<Bag>>> = Rc::new(RefCell::new(None));
    let mut dom = VirtualDom::new(app);
    dom.provide_root_context(bag_slot.clone());
    dom.rebuild_to_vec();

    let (controller, transient_sig, gesture_msg, handle_preview, selection, bridge, _reg) =
        bag_slot.borrow().as_ref().unwrap().clone();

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

    let rail = controller
        .candidates()
        .into_iter()
        .find_map(|c| match c.item {
            PlacementItem::MagneticRail { rail } => Some(rail),
            _ => None,
        })
        .expect("resolved rail");
    let rail_id = rail.id.clone();
    controller
        .set_rail_length(&rail_id, 20.0)
        .expect("set rail length");
    let start_rail = match controller.candidate(&rail_id).unwrap().item {
        PlacementItem::MagneticRail { rail } => rail,
        _ => panic!("expected rail"),
    };

    let handle_id = format!("mag-rail-handle:{rail_id}");
    let handles = vec![ViewerHandle {
        id: handle_id.clone(),
        x: start_rail.channel_center.x as f32,
        y: start_rail.channel_center.y as f32,
        z: 3.8,
        tangent_x: start_rail.tangent.x as f32,
        tangent_y: start_rail.tangent.y as f32,
        normal_x: start_rail.normal.x as f32,
        normal_y: start_rail.normal.y as f32,
        length: start_rail.length as f32,
        invalid: false,
        target: ViewerHandleTarget::MagneticRail {
            rail_id: rail_id.clone(),
        },
    }];
    let gesture = Rc::new(RefCell::new(CaseDrag::default()));
    let identity = ViewerIdentity {
        scope: scope.clone(),
        snapshot_token: accepted.token,
        revision: accepted.document.revision,
        renderer_sequence: 1,
    };
    let make_ctx = || CaseGestureContext {
        scene: &scene,
        identity: &identity,
        settings: None,
        handles: &handles,
        gesture: &gesture,
        preview: handle_preview,
        message: gesture_msg,
        selection,
        runtime: &runtime,
        live_preview: true,
        placement: controller,
        transient: None,
        bridge: None,
    };

    let delta = [
        (start_rail.channel_center.x + start_rail.tangent.x * 5.0) as f32,
        (start_rail.channel_center.y + start_rail.tangent.y * 5.0) as f32,
        3.8,
    ];
    handle_case_gesture(
        make_ctx(),
        HandleGesturePhase::Start,
        &handle_id,
        Some([
            start_rail.channel_center.x as f32,
            start_rail.channel_center.y as f32,
            3.8,
        ]),
    );
    assert_eq!(controller.selected_id().as_deref(), Some(rail_id.as_str()));
    handle_case_gesture(
        make_ctx(),
        HandleGesturePhase::Move,
        &handle_id,
        Some(delta),
    );
    handle_case_gesture(make_ctx(), HandleGesturePhase::End, &handle_id, Some(delta));

    let moved = controller.candidate(&rail_id).unwrap().item.at();
    assert!(
        (moved.x - start_rail.at.x).hypot(moved.y - start_rail.at.y) > 1.0,
        "drag end must update rail along track"
    );
    assert_eq!(
        runtime.model().accepted.as_ref().unwrap().document.revision,
        initial_rev
    );

    // Start -> Move -> Cancel restores pre-drag rail pose inside the open session.
    let cancel_pt = [
        (start_rail.channel_center.x - start_rail.tangent.x * 4.0) as f32,
        (start_rail.channel_center.y - start_rail.tangent.y * 4.0) as f32,
        3.8,
    ];
    handle_case_gesture(make_ctx(), HandleGesturePhase::Start, &handle_id, None);
    handle_case_gesture(
        make_ctx(),
        HandleGesturePhase::Move,
        &handle_id,
        Some(cancel_pt),
    );
    handle_case_gesture(make_ctx(), HandleGesturePhase::Cancel, &handle_id, None);
    let restored = controller.candidate(&rail_id).unwrap().item.at();
    assert!((restored.x - moved.x).abs() < 1e-6);
    assert!((restored.y - moved.y).abs() < 1e-6);
}

#[test]
fn edit_gaskets_viewport_handle_click_selects_without_moving_and_edits_length() {
    use crate::case_handles::ViewerHandleTarget;
    use crate::shared_viewer::{HandleGesturePhase, Viewport3dQueries};
    use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::PlacementItem;
    use boardstudio_model::model::{
        CaseClosureSpec, EnclosureArchitecture, GasketCarrier, GasketCompressionSpec, GasketStyle,
        PlateMode,
    };

    let runtime = new_native_runtime();
    let mut mech = default_mech_config("board");
    mech.architecture = EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Plate,
        plate_mode: PlateMode::Plated,
        compression: GasketCompressionSpec::poron_default(),
        closure: CaseClosureSpec::default_screws(),
        tuning: Default::default(),
        pad: Default::default(),
        two_piece: None,
    };
    let document = TestDoc::new("case-gasket-handle-edit")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 140.0, y: 80.0 })
        .with(|doc| doc.mechanical = Some(mech))
        .build();
    runtime.open_project(document).unwrap();
    let scope = runtime.scope().unwrap();
    let accepted = runtime.model().accepted.unwrap();
    let (assembly, _) = resolved_mechanical_cached(&accepted, &scope).expect("resolved mechanical");
    let scene = Rc::new(CadScene {
        scope: scope.clone(),
        token: accepted.token,
        snapshot: accepted.clone(),
        result: Default::default(),
        prepared: Rc::new(boardstudio_model::model::PreparedCaseAssemblyIR {
            revision: accepted.document.revision,
            bodies: vec![],
        }),
        physical_fingerprint: None,
        mechanical: Some(Rc::new((*assembly).clone())),
        fidelity: CaseSceneFidelity::Exact,
        contours: Rc::from([]),
    });

    type Bag = (
        PlacementDraftController,
        Signal<TransientView>,
        Signal<Option<String>>,
        Signal<Option<Vec<ViewerHandle>>>,
        CaseSelection,
        Viewport3dControlBridge,
        u64,
    );
    fn app() -> Element {
        let slot = use_context::<Rc<RefCell<Option<Bag>>>>();
        let controller = use_placement_draft_controller();
        let transient = use_signal(TransientView::default);
        let gesture_msg = use_signal(|| None::<String>);
        let handle_preview = use_signal(|| None::<Vec<ViewerHandle>>);
        let selection = CaseSelection {
            layer: use_signal(|| None),
            display: use_signal(std::collections::BTreeMap::new),
        };
        let bridge = Viewport3dControlBridge::default();
        let reg = bridge.register_viewport(Viewport3dQueries {
            dispatch: Rc::new(|_| {}),
            project_points: Rc::new(|_| Vec::new()),
            canvas_css_size: Rc::new(|| (800.0, 600.0)),
            pick_at_client: Rc::new(|_, _| None),
            point_on_plane_at_client: Rc::new(|_, _, _| None),
            camera_pose: Rc::new(|| Some([0.0, 0.0, 40.0, 0.0, 0.0, 1.0, 1.0])),
        });
        *slot.borrow_mut() = Some((
            controller,
            transient,
            gesture_msg,
            handle_preview,
            selection,
            bridge,
            reg,
        ));
        rsx! {}
    }

    let bag_slot: Rc<RefCell<Option<Bag>>> = Rc::new(RefCell::new(None));
    let mut dom = VirtualDom::new(app);
    dom.provide_root_context(bag_slot.clone());
    dom.rebuild_to_vec();
    let (controller, transient_sig, gesture_msg, handle_preview, selection, bridge, _reg) =
        bag_slot.borrow().as_ref().unwrap().clone();

    controller
        .enter(
            &runtime,
            &scope,
            0,
            Some(transient_sig),
            Some(&bridge),
            None,
        )
        .unwrap();

    let support = controller
        .candidates()
        .into_iter()
        .find_map(|c| match c.item {
            PlacementItem::GasketSupport { support } => Some(support),
            _ => None,
        })
        .expect("resolved gasket support");
    let support_id = support.id.clone();
    let handle_id = format!("gasket-handle:{support_id}");
    let handles = vec![ViewerHandle {
        id: handle_id.clone(),
        x: support.at.x as f32,
        y: support.at.y as f32,
        z: 9.0,
        tangent_x: support.tangent.x as f32,
        tangent_y: support.tangent.y as f32,
        normal_x: support.normal.x as f32,
        normal_y: support.normal.y as f32,
        length: support.length as f32,
        invalid: false,
        target: ViewerHandleTarget::Gasket {
            support_id: support_id.clone(),
        },
    }];
    let gesture = Rc::new(RefCell::new(CaseDrag::default()));
    let identity = ViewerIdentity {
        scope: scope.clone(),
        snapshot_token: accepted.token,
        revision: accepted.document.revision,
        renderer_sequence: 1,
    };
    let make_ctx = || CaseGestureContext {
        scene: &scene,
        identity: &identity,
        settings: None,
        handles: &handles,
        gesture: &gesture,
        preview: handle_preview,
        message: gesture_msg,
        selection,
        runtime: &runtime,
        live_preview: true,
        placement: controller,
        transient: None,
        bridge: None,
    };

    // Pure click (Start -> End at an off-center handle point without Move) selects the
    // gasket handle without jumping its center or pinning it.
    let click_pt = [
        (support.at.x + support.tangent.x * 8.0) as f32,
        (support.at.y + support.tangent.y * 8.0) as f32,
        9.0,
    ];
    handle_case_gesture(
        make_ctx(),
        HandleGesturePhase::Start,
        &handle_id,
        Some(click_pt),
    );
    handle_case_gesture(
        make_ctx(),
        HandleGesturePhase::End,
        &handle_id,
        Some(click_pt),
    );
    assert_eq!(
        controller.selected_id().as_deref(),
        Some(support_id.as_str())
    );
    assert_eq!(
        selection.layer_id(&scope),
        format!("gasket:{support_id}:lower")
    );
    let after_click = controller.candidate(&support_id).unwrap();
    assert!(!after_click.pinned);
    assert!((after_click.item.at().x - support.at.x).abs() < 1e-6);
    assert!((after_click.item.at().y - support.at.y).abs() < 1e-6);

    // Resizing the selected gasket support updates both projected 3D handle length and live proxy.
    let target_len = if (support.length - 40.0).abs() > 1e-6 {
        40.0
    } else {
        20.0
    };
    controller
        .set_gasket_support_length(&support_id, target_len)
        .expect("valid length update");
    let projected_handles = controller
        .with_session(|session| {
            crate::case_handles::project_placement_handles(
                &scene,
                &session.draft,
                &session.evaluations,
                &session.config,
            )
        })
        .unwrap();
    let updated_handle = projected_handles
        .iter()
        .find(|h| h.id == handle_id)
        .expect("updated gasket handle");
    assert!((f64::from(updated_handle.length) - target_len).abs() < 1e-4);

    // Picked ID helper resolves compiled, live-proxy, and tadpole gasket IDs.
    assert_eq!(picked_gasket_support_id("gasket:s1:lower"), Some("s1"));
    assert_eq!(
        picked_gasket_support_id("live-proxy:gasket:s1:upper"),
        Some("s1")
    );
    assert_eq!(picked_gasket_support_id("gasket:s1:tadpole"), Some("s1"));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn failed_placement_enter_resets_edit_mode_and_surfaces_error() {
    use crate::cad_presentation::test_support::contains_rendered_text;
    use crate::shared_viewer::CaseDisplay;
    use crate::{ResolvedAppearance, WorkspaceState, use_test_case_generation_state};
    use boardstudio_web_ui_model::{Workspace, store::use_app_store_test_provider};

    // Build a synthetic displayed scene while keeping the runtime empty (no accepted
    // project) so `MountedCanvas` renders the viewport overlay and `enter()` returns Err.
    let seed_rt = new_native_runtime();
    let seed_doc = TestDoc::new("seed-scene")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 80.0, y: 60.0 })
        .with(|doc| doc.mechanical = Some(default_mech_config("board")))
        .build();
    seed_rt.open_project(seed_doc).unwrap();
    let seed_scope = seed_rt.scope().unwrap();
    let seed_accepted = seed_rt.model().accepted.unwrap();
    let (seed_asm, _) =
        resolved_mechanical_cached(&seed_accepted, &seed_scope).expect("resolved mechanical");
    let displayed_scene = Rc::new(CadScene {
        scope: seed_scope.clone(),
        token: seed_accepted.token,
        snapshot: seed_accepted,
        result: Default::default(),
        prepared: Rc::new(boardstudio_model::model::PreparedCaseAssemblyIR {
            revision: 1,
            bodies: vec![],
        }),
        physical_fingerprint: None,
        mechanical: Some(Rc::new((*seed_asm).clone())),
        fidelity: CaseSceneFidelity::FastPreview,
        contours: Rc::from([]),
    });

    type Bag = (
        PlacementDraftController,
        crate::workspace::CaseWorkspaceState,
        Signal<Option<String>>,
    );
    fn app() -> Element {
        let slot = use_context::<Rc<RefCell<Option<Bag>>>>();
        let scene_ctx = use_context::<Rc<CadScene>>();
        let runtime = use_context::<Rc<Runtime>>();
        let store = use_app_store_test_provider(runtime);
        let workspace = use_signal(|| Workspace::Case);
        use_context_provider(|| WorkspaceState(workspace));
        use_context_provider(|| store.instance_selection);
        let selected = use_signal(|| None);
        let anchor = use_signal(|| None);
        use_context_provider(|| SelectionAdapter::new(selected, anchor));
        let appearance = use_memo(|| "dark");
        use_context_provider(|| ResolvedAppearance(appearance));
        use_test_case_generation_state();
        let selection = CaseSelection {
            layer: use_signal(|| None),
            display: use_signal(std::collections::BTreeMap::new),
        };
        use_context_provider(|| selection);
        let case_state = crate::workspace::use_case_workspace_state();
        let placement = use_placement_draft_controller();
        use_context_provider(|| placement);
        let scope = use_context::<Scope>();
        let drag_msg = use_signal(|| None::<String>);
        *slot.borrow_mut() = Some((placement, case_state, drag_msg));
        let _ = drag_msg;
        rsx! {
            CaseViewportStage {
                source: CaseViewportSource {
                    scope,
                    displayed_scene: Some(scene_ctx),
                    exact_scene: None,
                    preview: None,
                },
                keycaps_preview: None,
                model_rows: None,
                selected_layer: String::new(),
                display: CaseDisplay::default(),
                selected_reference: None,
            }
        }
    }

    // Runtime with NO accepted project causes placement.enter() to return Err.
    let runtime = new_native_runtime();
    let bag_slot: Rc<RefCell<Option<Bag>>> = Rc::new(RefCell::new(None));
    let mut dom = VirtualDom::new(app);
    dom.provide_root_context(runtime);
    dom.provide_root_context(seed_scope);
    dom.provide_root_context(displayed_scene);
    dom.provide_root_context(bag_slot.clone());
    dom.rebuild_to_vec();

    let (placement, case_state, _drag_msg) = *bag_slot.borrow().as_ref().unwrap();
    let mut edit_mode = case_state.edit_mode();
    assert_eq!(edit_mode(), None);

    // Toggling Edit gaskets (0) fails enter() and must reset edit_mode back to None
    // while keeping placement.error() visible even though placement_session is None.
    edit_mode.set(Some(0));
    run_queued_tasks(&mut dom);
    dom.render_immediate_to_vec();
    run_queued_tasks(&mut dom);
    dom.render_immediate_to_vec();

    assert_eq!(
        edit_mode(),
        None,
        "failed enter() must unpress toolbar mode"
    );
    assert!(!placement.is_active());
    let enter_err = placement.error().expect("enter() failure stored error");
    assert!(
        contains_rendered_text(&dom, &enter_err),
        "viewport must render placement.error() even when session is None: {enter_err}"
    );

    // Stale and placement.error() both take priority over any older drag message.
    assert_eq!(
        resolve_placement_priority_message(None, Some(enter_err.clone())),
        Some(enter_err)
    );
}

#[test]
fn failed_mount_drag_surfaces_mount_error_not_gasket_copy() {
    use crate::case_handles::ViewerHandleTarget;
    use crate::shared_viewer::{HandleGesturePhase, Viewport3dQueries};
    use boardstudio_core_mechanical::mechanical::change::MountCollection as Collection;
    use boardstudio_model::model::{
        CaseClosureSpec, ClosureMount, ClosureMountKind, EnclosureArchitecture, GasketCarrier,
        GasketCompressionSpec, GasketStyle, Mount, MountKind, PlateMode,
    };

    let runtime = new_native_runtime();
    let mut mech = default_mech_config("board");
    mech.architecture = EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Plate,
        plate_mode: PlateMode::Plated,
        compression: GasketCompressionSpec::poron_default(),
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
    // The mount pins a region id that does not exist, so the drag can
    // never snap onto an eligible closure site.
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
    mech.closure_mounts = Some(vec![missing_region]);
    let document = TestDoc::new("failed-mount-drag")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 120.0, y: 80.0 })
        .with(|doc| doc.mechanical = Some(mech))
        .build();
    runtime.open_project(document).unwrap();
    let scope = runtime.scope().unwrap();
    let accepted = runtime.model().accepted.unwrap();
    let (assembly, _) = resolved_mechanical_cached(&accepted, &scope).expect("resolved mechanical");
    let scene = Rc::new(CadScene {
        scope: scope.clone(),
        token: accepted.token,
        snapshot: accepted.clone(),
        result: Default::default(),
        prepared: Rc::new(boardstudio_model::model::PreparedCaseAssemblyIR {
            revision: accepted.document.revision,
            bodies: vec![],
        }),
        physical_fingerprint: None,
        mechanical: Some(Rc::new((*assembly).clone())),
        fidelity: CaseSceneFidelity::Exact,
        contours: Rc::from([]),
    });

    type Bag = (
        PlacementDraftController,
        Signal<TransientView>,
        Signal<Option<String>>,
        Signal<Option<Vec<ViewerHandle>>>,
        CaseSelection,
        Viewport3dControlBridge,
        u64,
    );
    fn app() -> Element {
        let slot = use_context::<Rc<RefCell<Option<Bag>>>>();
        let controller = use_placement_draft_controller();
        let transient = use_signal(TransientView::default);
        let gesture_msg = use_signal(|| None::<String>);
        let handle_preview = use_signal(|| None::<Vec<ViewerHandle>>);
        let selection = CaseSelection {
            layer: use_signal(|| None),
            display: use_signal(std::collections::BTreeMap::new),
        };
        let bridge = Viewport3dControlBridge::default();
        let reg = bridge.register_viewport(Viewport3dQueries {
            dispatch: Rc::new(|_| {}),
            project_points: Rc::new(|_| Vec::new()),
            canvas_css_size: Rc::new(|| (800.0, 600.0)),
            pick_at_client: Rc::new(|_, _| None),
            point_on_plane_at_client: Rc::new(|_, _, _| None),
            camera_pose: Rc::new(|| Some([0.0, 0.0, 40.0, 0.0, 0.0, 1.0, 1.0])),
        });
        *slot.borrow_mut() = Some((
            controller,
            transient,
            gesture_msg,
            handle_preview,
            selection,
            bridge,
            reg,
        ));
        rsx! {}
    }

    let bag_slot: Rc<RefCell<Option<Bag>>> = Rc::new(RefCell::new(None));
    let mut dom = VirtualDom::new(app);
    dom.provide_root_context(bag_slot.clone());
    dom.rebuild_to_vec();
    let (controller, transient_sig, gesture_msg, handle_preview, selection, bridge, _reg) =
        bag_slot.borrow().as_ref().unwrap().clone();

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
    let handles = vec![ViewerHandle {
        id: "case-mount:closure/magnet:missing-region:0".into(),
        x: 10.0,
        y: 10.0,
        z: 1.0,
        tangent_x: 1.0,
        tangent_y: 0.0,
        normal_x: 0.0,
        normal_y: 1.0,
        length: 3.2,
        invalid: false,
        target: ViewerHandleTarget::Mount {
            owner: Collection::Closure,
            mount_id: "magnet:missing-region:0".into(),
        },
    }];
    let gesture = Rc::new(RefCell::new(CaseDrag::default()));
    let identity = ViewerIdentity {
        scope: scope.clone(),
        snapshot_token: accepted.token,
        revision: accepted.document.revision,
        renderer_sequence: 1,
    };
    let make_ctx = || CaseGestureContext {
        scene: &scene,
        identity: &identity,
        settings: None,
        handles: &handles,
        gesture: &gesture,
        preview: handle_preview,
        message: gesture_msg,
        selection,
        runtime: &runtime,
        live_preview: true,
        placement: controller,
        transient: None,
        bridge: None,
    };

    handle_case_gesture(
        make_ctx(),
        HandleGesturePhase::Start,
        "case-mount:closure/magnet:missing-region:0",
        Some([10.0, 10.0, 0.0]),
    );
    handle_case_gesture(
        make_ctx(),
        HandleGesturePhase::Move,
        "case-mount:closure/magnet:missing-region:0",
        Some([30.0, 20.0, 0.0]),
    );
    let move_msg = gesture_msg().expect("move error message");
    assert!(move_msg.contains("eligible closure site"), "{move_msg}");
    assert!(
        !move_msg.contains("gasket perimeter position"),
        "{move_msg}"
    );

    handle_case_gesture(
        make_ctx(),
        HandleGesturePhase::End,
        "case-mount:closure/magnet:missing-region:0",
        Some([30.0, 20.0, 0.0]),
    );
    let end_msg = gesture_msg().expect("end error message");
    assert!(end_msg.contains("eligible closure site"), "{end_msg}");
    assert!(!end_msg.contains("gasket perimeter position"), "{end_msg}");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn instant_drag_clears_placement_error_cancels_cleanly_and_commits_once() {
    use crate::case_handles::ViewerHandleTarget;
    use crate::mechanical_settings::use_mechanical_settings;
    use crate::shared_viewer::{HandleGesturePhase, Viewport3dQueries};
    use boardstudio_model::model::EnclosureArchitecture;
    use boardstudio_web_ui_model::{Workspace, store::use_app_store_test_provider};

    // Seed scope for the failed enter (empty runtime has no accepted snapshot).
    let seed_rt = new_native_runtime();
    let seed_doc = TestDoc::new("legacy-seed")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 120.0, y: 80.0 })
        .with(|doc| doc.mechanical = Some(default_mech_config("board")))
        .build();
    seed_rt.open_project(seed_doc).unwrap();
    let seed_scope = seed_rt.scope().unwrap();

    let runtime = new_native_runtime();
    let mut mech = default_mech_config("board");
    mech.architecture = EnclosureArchitecture::plate_tab_gasket_default();
    let document = TestDoc::new("legacy-drag-clears-error")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 120.0, y: 80.0 })
        .with(|doc| doc.mechanical = Some(mech))
        .build();
    runtime.open_project(document).unwrap();
    let scope = runtime.scope().unwrap();
    let accepted = runtime.model().accepted.unwrap();
    let (assembly, _) = resolved_mechanical_cached(&accepted, &scope).expect("resolved mechanical");
    let support_id = assembly
        .gasket_supports
        .first()
        .expect("gasket support")
        .id
        .clone();
    let scene = Rc::new(CadScene {
        scope: scope.clone(),
        token: accepted.token,
        snapshot: accepted.clone(),
        result: Default::default(),
        prepared: Rc::new(boardstudio_model::model::PreparedCaseAssemblyIR {
            revision: accepted.document.revision,
            bodies: vec![],
        }),
        physical_fingerprint: None,
        mechanical: Some(Rc::new((*assembly).clone())),
        fidelity: CaseSceneFidelity::Exact,
        contours: Rc::from([]),
    });

    type Bag = (
        PlacementDraftController,
        MechanicalSettingsState,
        Signal<Option<String>>,
        Signal<Option<Vec<ViewerHandle>>>,
        CaseSelection,
    );
    fn app() -> Element {
        let slot = use_context::<Rc<RefCell<Option<Bag>>>>();
        let mut store = use_app_store_test_provider(use_context::<Rc<Runtime>>());
        use_hook(move || store.workspace.set(Workspace::Case));
        let case_state = crate::workspace::use_case_workspace_state();
        let on_finding = use_callback(|_: String| {});
        let settings = use_mechanical_settings(case_state, on_finding);
        let controller = use_placement_draft_controller();
        let gesture_msg = use_signal(|| None::<String>);
        let handle_preview = use_signal(|| None::<Vec<ViewerHandle>>);
        let selection = CaseSelection {
            layer: use_signal(|| None),
            display: use_signal(std::collections::BTreeMap::new),
        };
        *slot.borrow_mut() = Some((controller, settings, gesture_msg, handle_preview, selection));
        rsx! {}
    }
    let bag_slot: Rc<RefCell<Option<Bag>>> = Rc::new(RefCell::new(None));
    let mut dom = VirtualDom::new(app);
    dom.provide_root_context(runtime.clone());
    dom.provide_root_context(bag_slot.clone());
    dom.rebuild_to_vec();
    let (controller, settings, gesture_msg, handle_preview, selection) =
        bag_slot.borrow().as_ref().unwrap().clone();

    // Failed enter on the empty seed runtime's counterpart: use a fresh empty runtime.
    let empty_runtime = new_native_runtime();
    let err = controller
        .enter(&empty_runtime, &seed_scope, 1, None, None, None)
        .expect_err("enter without accepted snapshot fails");
    assert_eq!(controller.error().as_deref(), Some(err.as_str()));
    assert_eq!(
        resolve_placement_priority_message(None, controller.error()),
        Some(err.clone())
    );

    let handle_id = format!("gasket-handle:{support_id}");
    let handles = vec![ViewerHandle {
        id: handle_id.clone(),
        x: 10.0,
        y: 10.0,
        z: 1.0,
        tangent_x: 1.0,
        tangent_y: 0.0,
        normal_x: 0.0,
        normal_y: 1.0,
        length: 8.0,
        invalid: false,
        target: ViewerHandleTarget::Gasket {
            support_id: support_id.clone(),
        },
    }];
    let gesture = Rc::new(RefCell::new(CaseDrag::default()));
    let identity = ViewerIdentity {
        scope: scope.clone(),
        snapshot_token: accepted.token,
        revision: accepted.document.revision,
        renderer_sequence: 1,
    };
    let _ = Viewport3dQueries {
        dispatch: Rc::new(|_| {}),
        project_points: Rc::new(|_| Vec::new()),
        canvas_css_size: Rc::new(|| (800.0, 600.0)),
        pick_at_client: Rc::new(|_, _| None),
        point_on_plane_at_client: Rc::new(|_, _, _| None),
        camera_pose: Rc::new(|| Some([0.0, 0.0, 40.0, 0.0, 0.0, 1.0, 1.0])),
    };
    let make_ctx = || CaseGestureContext {
        scene: &scene,
        identity: &identity,
        settings: Some(&settings),
        handles: &handles,
        gesture: &gesture,
        preview: handle_preview,
        message: gesture_msg,
        selection,
        runtime: &runtime,
        live_preview: false,
        placement: controller,
        transient: None,
        bridge: None,
    };
    handle_case_gesture(
        make_ctx(),
        HandleGesturePhase::Start,
        &handle_id,
        Some([10.0, 10.0, 0.0]),
    );
    assert!(
        controller.error().is_none(),
        "a new drag must clear stale placement error, got {:?}",
        controller.error()
    );
    assert!(gesture_msg().is_some(), "drag feedback surfaces");
    assert!(!controller.is_active(), "no placement session opens");

    let revision = || runtime.model().accepted.unwrap().document.revision;
    let start_revision = revision();
    let support = &assembly.gasket_supports[0];
    let target = [
        (support.at.x + support.tangent.x * 3.0) as f32,
        (support.at.y + support.tangent.y * 3.0) as f32,
        1.0,
    ];

    // Move reposes the dragged handle from the ephemeral draft; Cancel
    // drops it with zero revisions.
    handle_case_gesture(
        make_ctx(),
        HandleGesturePhase::Move,
        &handle_id,
        Some(target),
    );
    let moved = handle_preview().expect("instant drag reposes handles");
    assert!(
        (moved[0].x - handles[0].x).hypot(moved[0].y - handles[0].y) > 1.0,
        "{:?}",
        moved[0]
    );
    handle_case_gesture(make_ctx(), HandleGesturePhase::Cancel, &handle_id, None);
    assert!(handle_preview().is_none());
    assert!(controller.with_instant(|_| ()).is_none());
    assert_eq!(revision(), start_revision);

    // Blocked instant drag (12 mm into sibling overlap) refuses commit and surfaces message.
    let blocked_target = [
        (support.at.x + support.tangent.x * 12.0) as f32,
        (support.at.y + support.tangent.y * 12.0) as f32,
        1.0,
    ];
    handle_case_gesture(
        make_ctx(),
        HandleGesturePhase::Start,
        &handle_id,
        Some([support.at.x as f32, support.at.y as f32, 1.0]),
    );
    handle_case_gesture(
        make_ctx(),
        HandleGesturePhase::Move,
        &handle_id,
        Some(blocked_target),
    );
    let move_msg = gesture_msg().expect("blocked instant drag move surfaces overlap guidance");
    assert!(move_msg.contains("Overlaps gasket support"), "{move_msg}");
    assert!(!move_msg.contains("Release to place"), "{move_msg}");
    handle_case_gesture(
        make_ctx(),
        HandleGesturePhase::End,
        &handle_id,
        Some(blocked_target),
    );
    assert_eq!(revision(), start_revision);
    assert!(controller.with_instant(|_| ()).is_none());
    let blocked_msg = gesture_msg().expect("blocked instant drag surfaces overlap error");
    assert!(
        blocked_msg.contains("Overlaps gasket support"),
        "{blocked_msg}"
    );

    // Clear release commits the drag as exactly one revision.
    for phase in [HandleGesturePhase::Start, HandleGesturePhase::Move] {
        let point = match phase {
            HandleGesturePhase::Start => [support.at.x as f32, support.at.y as f32, 1.0],
            _ => target,
        };
        handle_case_gesture(make_ctx(), phase, &handle_id, Some(point));
    }
    handle_case_gesture(
        make_ctx(),
        HandleGesturePhase::End,
        &handle_id,
        Some(target),
    );
    assert_eq!(revision(), start_revision + 1, "{:?}", gesture_msg());
    assert!(controller.with_instant(|_| ()).is_none());
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn mechanical_settings_forwards_loaded_mounting_hole_to_placement_controller() {
    use crate::case_viewport::placement_draft::PlacementApplyOutcome;
    use crate::mechanical_settings::use_mechanical_settings;
    use boardstudio_model::model::{Mount, MountKind};
    use boardstudio_web_ui_model::{Workspace, store::use_app_store_test_provider};

    let runtime = new_native_runtime();
    let mut mech = default_mech_config("board");
    mech.mounts = vec![Mount {
        id: "m1".into(),
        kind: MountKind::Boss,
        at: Vec2 { x: 40.0, y: 30.0 },
        hole_diameter: 2.2,
        boss_diameter: Some(4.5),
        height: Some(3.0),
    }];
    let document = TestDoc::new("settings-forwards-hole")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 120.0, y: 80.0 })
        .with(|doc| doc.mechanical = Some(mech))
        .build();
    runtime.open_project(document).unwrap();
    let scope = runtime.scope().unwrap();
    assert!(
        !runtime
            .model()
            .accepted
            .unwrap()
            .document
            .definitions
            .iter()
            .any(|def| {
                def.generator
                    .as_ref()
                    .is_some_and(|g| g.source == "ceoloide/mounting_hole_npth")
            })
    );

    type Bag = Rc<Cell<Option<(PlacementDraftController, bool)>>>;
    #[component]
    fn Child() -> Element {
        let bag = use_context::<Bag>();
        let case_state = use_context::<crate::workspace::CaseWorkspaceState>();
        let on_finding = use_callback(|_: String| {});
        let settings = use_mechanical_settings(case_state, on_finding);
        let placement = use_context::<PlacementDraftController>();
        bag.set(Some((placement, settings.hole.is_some())));
        rsx! {}
    }
    fn parent() -> Element {
        let mut store = use_app_store_test_provider(use_context::<Rc<Runtime>>());
        use_hook(move || store.workspace.set(Workspace::Case));
        let _case_state = crate::workspace::use_case_workspace_state();
        rsx! {
            Child {}
        }
    }

    let bag: Bag = Rc::new(Cell::new(None));
    let mut dom = VirtualDom::new(parent);
    dom.provide_root_context(runtime.clone());
    dom.provide_root_context(bag.clone());
    dom.rebuild_to_vec();
    for _ in 0..4 {
        run_queued_tasks(&mut dom);
        dom.render_immediate_to_vec();
        if bag.get().is_some_and(|(_, loaded)| loaded) {
            break;
        }
    }
    run_queued_tasks(&mut dom);
    let (controller, hole_loaded) = bag.get().expect("bag populated");
    assert!(hole_loaded, "use_mechanical_settings loaded mounting hole");

    controller
        .enter(&runtime, &scope, 1, None, None, None)
        .expect("enter placement mode");
    controller.select_item(Some("m1".into()));
    controller
        .nudge_selected(1.0, 0.0)
        .expect("nudge suspension mount");
    let outcome = controller
        .apply(&runtime, None, None, None)
        .expect("forwarded mounting hole allows closure apply");
    assert!(matches!(outcome, PlacementApplyOutcome::Applied));
    assert!(
        runtime
            .model()
            .accepted
            .unwrap()
            .document
            .definitions
            .iter()
            .any(|def| {
                def.generator
                    .as_ref()
                    .is_some_and(|g| g.source == "ceoloide/mounting_hole_npth")
            }),
        "forwarded mounting hole materialized PCB hole definition"
    );
}
