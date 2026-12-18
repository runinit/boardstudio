//! Shared VirtualDom hosts, document fixtures, and scheduler pumps for Case
//! workspace tests.
//!
//! Every item here is `#[cfg(test)]`-only so production and release WASM
//! builds never see it. Hosts compose the same hooks the production shells use
//! ([`use_case_workspace_state`](crate::workspace::use_case_workspace_state),
//! [`use_mechanical_settings`](crate::mechanical_settings::use_mechanical_settings),
//! [`use_placement_draft_controller`](crate::case_viewport::use_placement_draft_controller))
//! over [`TestDoc`] fixtures from [`boardstudio_web_runtime::test_support`];
//! render assertions keep living in `cad_presentation::test_support`.

#[cfg(not(target_arch = "wasm32"))]
use crate::cad_presentation::{CaseActionsSlot, compute_case_actions};
use crate::case_viewport::{PlacementDraftController, use_placement_draft_controller};
#[cfg(not(target_arch = "wasm32"))]
use crate::mechanical_settings::sections::hardware_placement::{
    HardwarePlacementPanel, HardwarePlacementView,
};
#[cfg(not(target_arch = "wasm32"))]
use crate::mechanical_settings::{
    MechanicalSettings, MechanicalSettingsRequest, MechanicalSettingsSlot, MechanicalSettingsState,
    Sender, use_mechanical_settings,
};
use crate::mechanical_settings::{PlacementView, use_placement_view_provider};
#[cfg(not(target_arch = "wasm32"))]
use crate::runtime::Runtime;
use crate::shared_viewer::{
    TransientView, ViewerHandle, Viewport3dCommand, Viewport3dControlBridge, Viewport3dQueries,
};
#[cfg(not(target_arch = "wasm32"))]
use crate::workspace::use_case_workspace_state;
#[cfg(not(target_arch = "wasm32"))]
use boardstudio_application::{Scope, SessionEpoch, SnapshotToken};
use boardstudio_core_mechanical::mechanical::battery_fit::BatteryFitResult;
#[cfg(not(target_arch = "wasm32"))]
use boardstudio_core_mechanical::mechanical::change::MechanicalTarget;
#[cfg(not(target_arch = "wasm32"))]
use boardstudio_core_mechanical::mechanical::change::MountCollection;
use boardstudio_core_mechanical::mechanical::datums::EnclosureDatums;
use boardstudio_core_mechanical::mechanical::live_interference::battery_section::{
    BatteryVerticalSection, SectionCutLine,
};
#[cfg(not(target_arch = "wasm32"))]
use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::PlacementItem;
use boardstudio_model::model::{
    BatteryPlacement, CaseClosureSpec, ClosureMount, ClosureMountKind, EnclosureArchitecture,
    GasketCarrier, GasketCompressionSpec, GasketStyle, MechanicalBattery, MechanicalBottomStyle,
    MechanicalConfiguration, MechanicalConstructionOwnership, MechanicalFeature,
    MechanicalMirrorPair, Mount, MountKind, PartDefinition, PhysicalBoardInstance, PlateMode,
    Pose2, ProjectDoc, SharedEnclosureSpec, Vec2, Vec3,
};
use boardstudio_web_runtime::test_support::{TestDoc, block_on, default_mech_config, flush_vdom};
use boardstudio_web_ui_model::finding_navigation::CaseTargetSelection;
#[cfg(not(target_arch = "wasm32"))]
use boardstudio_web_ui_model::state::{use_reactive_slot_eq, use_test_case_generation_state};
#[cfg(not(target_arch = "wasm32"))]
use boardstudio_web_ui_model::store::use_app_store_test_provider;
#[cfg(not(target_arch = "wasm32"))]
use boardstudio_web_ui_model::{ScopedOwner, Workspace};
#[cfg(not(target_arch = "wasm32"))]
use dioxus::core::Mutation;
use dioxus::core::{ScopeId, VirtualDom};
use dioxus::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

/// Poll the runtime's queued tasks once, as the browser's microtask queue would.
pub(crate) fn run_queued_tasks(dom: &mut VirtualDom) {
    flush_vdom(1, |cx| {
        let mut work = std::pin::pin!(dom.wait_for_work());
        let _ = std::future::Future::poll(work.as_mut(), cx);
        std::task::Poll::Ready(())
    });
}

/// Drive scheduler work and re-renders until placement effects settle, as the
/// browser's event loop would across frames.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn settle_dom(dom: &mut VirtualDom) {
    for _ in 0..4 {
        run_queued_tasks(dom);
        dom.render_immediate_to_vec();
    }
}

/// Render-then-poll scheduler rounds for hosts whose effects schedule follow-up
/// renders (automatic case generation, preview hosts).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn run_render_tasks(dom: &mut VirtualDom, rounds: usize) {
    for _ in 0..rounds {
        dom.render_immediate_to_vec();
        run_queued_tasks(dom);
    }
}

/// Render a settings section with typed inputs. Some controls must also work
/// without a runtime in context, even when the test owns a runtime.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn mount_section<P: Clone + 'static>(
    runtime: Option<Rc<Runtime>>,
    inputs: P,
    render: fn(P) -> Element,
) -> (VirtualDom, Vec<Mutation>) {
    let mut dom = VirtualDom::new(|| {
        let (inputs, render) = use_context::<(P, fn(P) -> Element)>();
        render(inputs)
    });
    if let Some(runtime) = runtime {
        dom.provide_root_context(runtime);
    }
    dom.provide_root_context((inputs, render));
    let edits = dom.rebuild_to_vec().edits;
    (dom, edits)
}

/// Mount a props-driven host with the runtime in root context, rebuilt once.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn mount_with_props<P>(
    component: fn(P) -> Element,
    props: P,
    runtime: &Rc<Runtime>,
) -> VirtualDom
where
    P: dioxus::core::Properties + 'static,
{
    let mut dom = VirtualDom::new_with_props(component, props);
    dom.provide_root_context(runtime.clone());
    dom.rebuild_to_vec();
    dom
}

/// Mount a bare controller plus transient view, both published as contexts.
pub(crate) fn mount_controller_dom() -> (VirtualDom, PlacementDraftController, Signal<TransientView>)
{
    mount_controller_with((), |_, _, _| rsx! {})
}

/// Publish the controller and transient view before running test-specific hooks.
pub(crate) fn mount_controller_with<C: Clone + 'static>(
    context: C,
    render: fn(C, PlacementDraftController, Signal<TransientView>) -> Element,
) -> (VirtualDom, PlacementDraftController, Signal<TransientView>) {
    let mut dom = VirtualDom::new(|| {
        let controller = use_placement_draft_controller();
        let transient = use_signal(TransientView::default);
        use_context_provider(|| controller);
        use_context_provider(|| transient);
        let render =
            use_context::<fn(C, PlacementDraftController, Signal<TransientView>) -> Element>();
        render(use_context::<C>(), controller, transient)
    });
    dom.provide_root_context(context);
    dom.provide_root_context(render);
    dom.rebuild_to_vec();
    let controller = dom.runtime().consume_context(ScopeId::APP).unwrap();
    let view = dom.runtime().consume_context(ScopeId::APP).unwrap();
    (dom, controller, view)
}

/// Mount a controller plus transient view plus the shared placement-view memo
/// the toolbar and inspector subscribe to during a drag.
pub(crate) fn mount_placement_view_dom() -> (
    VirtualDom,
    PlacementDraftController,
    Signal<TransientView>,
    PlacementView,
) {
    let (dom, controller, view) = mount_controller_with((), |_, controller, _| {
        use_placement_view_provider(controller);
        rsx! {}
    });
    let placement_view = dom.runtime().consume_context(ScopeId::APP).unwrap();
    (dom, controller, view, placement_view)
}

/// Register a mock 3D viewport seeded at `initial_pose`, recording dispatches
/// and tracking the pose across `SetPose` restores.
pub(crate) fn mock_bridge_with_pose(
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

/// Every hook a placement gesture or keyboard test needs: draft controller,
/// transient view, edit-mode signal, gesture message and handle preview, case
/// selection, and a mock 3D bridge. The host renders nothing, so tests set the
/// transient and edit mode after mounting.
#[derive(Clone)]
pub(crate) struct PlacementBag {
    pub controller: PlacementDraftController,
    pub transient: Signal<TransientView>,
    pub edit_mode: Signal<Option<usize>>,
    pub message: Signal<Option<String>>,
    pub preview: Signal<Option<Vec<ViewerHandle>>>,
    pub selection: CaseTargetSelection,
    pub bridge: Viewport3dControlBridge,
    pub commands: Rc<RefCell<Vec<Viewport3dCommand>>>,
    pub reg: u64,
}

#[derive(Clone, Copy)]
struct PlacementBagConfig {
    pose: [f32; 7],
    tracked: bool,
}

/// Mount a [`PlacementBag`]. A tracked bridge records dispatches and tracks
/// the pose (see [`mock_bridge_with_pose`]); an untracked one swallows
/// dispatches and reports a fixed pose.
pub(crate) fn mount_placement_bag(pose: [f32; 7], tracked: bool) -> (VirtualDom, PlacementBag) {
    fn app() -> Element {
        let slot = use_context::<Rc<RefCell<Option<PlacementBag>>>>();
        let config = use_context::<PlacementBagConfig>();
        let controller = use_placement_draft_controller();
        let transient = use_signal(TransientView::default);
        let edit_mode = use_signal(|| None::<usize>);
        let message = use_signal(|| None::<String>);
        let preview = use_signal(|| None::<Vec<ViewerHandle>>);
        let selection = CaseTargetSelection {
            layer: use_signal(|| None),
        };
        let (bridge, commands, reg) = if config.tracked {
            mock_bridge_with_pose(config.pose)
        } else {
            let bridge = Viewport3dControlBridge::default();
            let pose = config.pose;
            let reg = bridge.register_viewport(Viewport3dQueries {
                dispatch: Rc::new(|_| {}),
                project_points: Rc::new(|_| Vec::new()),
                canvas_css_size: Rc::new(|| (800.0, 600.0)),
                pick_at_client: Rc::new(|_, _| None),
                point_on_plane_at_client: Rc::new(|_, _, _| None),
                camera_pose: Rc::new(move || Some(pose)),
            });
            (bridge, Rc::new(RefCell::new(Vec::new())), reg)
        };
        *slot.borrow_mut() = Some(PlacementBag {
            controller,
            transient,
            edit_mode,
            message,
            preview,
            selection,
            bridge,
            commands,
            reg,
        });
        rsx! {}
    }
    let slot: Rc<RefCell<Option<PlacementBag>>> = Rc::new(RefCell::new(None));
    let mut dom = VirtualDom::new(app);
    dom.provide_root_context(slot.clone());
    dom.provide_root_context(PlacementBagConfig { pose, tracked });
    dom.rebuild_to_vec();
    let bag = slot.borrow().as_ref().unwrap().clone();
    (dom, bag)
}

/// Controller plus projected mechanical settings plus the gesture signals, for
/// tests that drive gestures against resolved settings.
#[derive(Clone)]
#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct SettingsBag {
    pub controller: PlacementDraftController,
    pub settings: MechanicalSettingsState,
    pub message: Signal<Option<String>>,
    pub preview: Signal<Option<Vec<ViewerHandle>>>,
    pub selection: CaseTargetSelection,
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn mount_settings_bag(runtime: &Rc<Runtime>) -> (VirtualDom, SettingsBag) {
    fn app() -> Element {
        let slot = use_context::<Rc<RefCell<Option<SettingsBag>>>>();
        let mut store = use_app_store_test_provider(use_context::<Rc<Runtime>>());
        use_hook(move || store.workspace.set(Workspace::Case));
        let case_state = use_case_workspace_state();
        let on_finding = use_callback(|_: String| {});
        let settings = use_mechanical_settings(case_state, on_finding);
        let controller = use_placement_draft_controller();
        let message = use_signal(|| None::<String>);
        let preview = use_signal(|| None::<Vec<ViewerHandle>>);
        *slot.borrow_mut() = Some(SettingsBag {
            controller,
            settings,
            message,
            preview,
            selection: case_state.selection().target,
        });
        rsx! {}
    }
    let slot: Rc<RefCell<Option<SettingsBag>>> = Rc::new(RefCell::new(None));
    let mut dom = VirtualDom::new(app);
    dom.provide_root_context(runtime.clone());
    dom.provide_root_context(slot.clone());
    dom.rebuild_to_vec();
    let bag = slot.borrow().as_ref().unwrap().clone();
    (dom, bag)
}

/// Mount the placement toolbar dock over workspace state, syncing placement
/// mode against the transient view.
#[derive(Clone, Copy)]
#[cfg(not(target_arch = "wasm32"))]
struct ToolbarShowHidden(bool);

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn mount_toolbar_dom(runtime: &Rc<Runtime>, show_hidden: bool) -> VirtualDom {
    fn app() -> Element {
        let runtime = use_context::<Rc<Runtime>>();
        crate::workspace::use_case_workspace_state();
        let show_hidden = use_context::<ToolbarShowHidden>().0;
        let transient = use_signal(|| TransientView {
            show_hidden,
            ..Default::default()
        });
        use_context_provider(|| crate::cad_presentation::CaseTransientView(transient));
        let _ = crate::case_viewport::use_placement_mode_sync(
            &runtime.scope().unwrap(),
            transient,
            None,
        );
        rsx! {
            boardstudio_web_ui_shared::tool_dock::ToolDock {
                crate::cad_presentation::CasePlacementToolbarControls {}
            }
        }
    }
    let mut dom = VirtualDom::new(app);
    dom.provide_root_context(runtime.clone());
    dom.provide_root_context(ToolbarShowHidden(show_hidden));
    dom.rebuild_to_vec();
    dom
}

/// Mount a [`HardwarePlacementPanel`] for `view` with no-op callbacks,
/// returning the initial-build edits alongside the dom.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn mount_placement_panel(view: HardwarePlacementView) -> (VirtualDom, Vec<Mutation>) {
    fn host() -> Element {
        let view = use_context::<HardwarePlacementView>();
        rsx! {
            HardwarePlacementPanel {
                view,
                on_select: |_| {},
                on_set_position: |_| {},
                on_nudge: |_| {},
                on_toggle_pin: |_| {},
            }
        }
    }
    let mut dom = VirtualDom::new(host);
    dom.provide_root_context(view);
    let edits = dom.rebuild_to_vec().edits;
    (dom, edits)
}

/// Install the standard Case settings providers (test store pinned to the Case
/// workspace, workspace state, settings slot, instance selection, generation
/// state) and return the projected settings state.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn use_case_settings_shell() -> MechanicalSettingsState {
    let mut store = use_app_store_test_provider(use_context::<Rc<Runtime>>());
    use_hook(move || store.workspace.set(Workspace::Case));
    let case_state = use_case_workspace_state();
    let on_finding = use_callback(|_: String| {});
    let state = use_mechanical_settings(case_state, on_finding);
    let slot = use_reactive_slot_eq(state.clone());
    use_context_provider(|| MechanicalSettingsSlot(slot));
    use_context_provider(|| store.instance_selection);
    use_test_case_generation_state();
    state
}

/// Provide the case-actions slot the build cards consume.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn use_case_test_actions(generation_ready: bool) {
    let actions = compute_case_actions(generation_ready);
    let actions_slot = use_reactive_slot_eq(actions);
    use_context_provider(|| CaseActionsSlot(actions_slot));
}

/// Mount the full [`MechanicalSettings`] inspector over the settings shell.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn mount_full_settings(runtime: &Rc<Runtime>) -> VirtualDom {
    fn host() -> Element {
        use_case_settings_shell();
        use_case_test_actions(true);
        rsx! { MechanicalSettings { basics_only: false } }
    }
    let mut dom = VirtualDom::new(host);
    dom.provide_root_context(runtime.clone());
    dom.rebuild_to_vec();
    dom
}

/// The fixed scope stub [`Sender`] hosts submit requests under.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn test_sender_scope() -> Scope {
    Scope {
        session_epoch: SessionEpoch(0),
        scope_epoch: 0,
        document_id: "doc".into(),
        board_id: "board".into(),
        instance_id: None,
    }
}

/// A no-op [`Sender`] for rendering settings sections without a runtime.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn use_test_sender() -> Sender {
    let identity = use_signal(|| ScopedOwner::new(test_sender_scope(), SnapshotToken(0), 1));
    let on_request = use_callback(|_: MechanicalSettingsRequest| {});
    Sender {
        identity: identity.into(),
        on_request,
    }
}

/// A mounted [`Sender`] that captures each submitted [`MechanicalSettingsRequest`]
/// so local commit-path tests can drive production `*_commit` closures.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn capture_sender() -> (
    VirtualDom,
    Sender,
    Signal<Option<MechanicalSettingsRequest>>,
) {
    let owner = ScopedOwner::new(test_sender_scope(), SnapshotToken(0), 1);
    let (dom, _) = mount_section(None, owner, |owner| {
        let mut request = use_signal(|| None);
        let send = Sender {
            identity: use_signal(|| owner).into(),
            on_request: use_callback(move |req| request.set(Some(req))),
        };
        use_context_provider(|| (send, request));
        rsx! {}
    });
    let (send, request): (Sender, Signal<Option<MechanicalSettingsRequest>>) =
        dom.runtime().consume_context(ScopeId::APP).unwrap();
    (dom, send, request)
}

pub(crate) fn placement_test_doc() -> ProjectDoc {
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

pub(crate) fn battery_test_doc() -> ProjectDoc {
    let mut doc = placement_test_doc();
    doc.mechanical.as_mut().unwrap().battery = Some(manual_battery(
        None,
        Vec3 {
            x: 20.0,
            y: 12.0,
            z: 4.0,
        },
        Vec2 { x: 40.0, y: 30.0 },
        Vec2 { x: 52.0, y: 30.0 },
    ));
    doc
}

pub(crate) fn magnetic_rails_test_doc() -> ProjectDoc {
    let mut mech = default_mech_config("board");
    mech.architecture = gasket_architecture(
        GasketStyle::PoronStrip,
        GasketCarrier::Plate,
        PlateMode::Plated,
        CaseClosureSpec::default_magnetic_rails(),
    );
    TestDoc::new("magnetic-rails-placement")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 180.0, y: 80.0 })
        .with(|doc| {
            doc.mechanical = Some(mech);
        })
        .build()
}

pub(crate) fn centered_battery_doc() -> ProjectDoc {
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

/// Load the bundled mounting-hole template synchronously, as placement tests
/// must before staging hole-pinned edits.
pub(crate) fn load_mounting_hole() -> Rc<PartDefinition> {
    block_on(crate::parts::load_mounting_hole_definition()).unwrap()
}

/// The left/right halves of a split-pair fixture; only the board ids and
/// per-half mechanical configs vary across tests.
pub(crate) fn split_pair_instances(
    left_board_id: &str,
    left_mechanical: Option<MechanicalConfiguration>,
    right_board_id: &str,
    right_mechanical: Option<MechanicalConfiguration>,
) -> Vec<PhysicalBoardInstance> {
    vec![
        PhysicalBoardInstance {
            id: "left".into(),
            name: "Left".into(),
            board_id: left_board_id.into(),
            half: "left".into(),
            role: String::new(),
            flipped: false,
            controller_part_id: None,
            mechanical: left_mechanical,
            mechanical_disabled: false,
            construction_ownership: MechanicalConstructionOwnership::Pair,
            mechanical_identity_reservation: None,
        },
        PhysicalBoardInstance {
            id: "right".into(),
            name: "Right".into(),
            board_id: right_board_id.into(),
            half: "right".into(),
            role: String::new(),
            flipped: true,
            controller_part_id: None,
            mechanical: right_mechanical,
            mechanical_disabled: false,
            construction_ownership: MechanicalConstructionOwnership::Pair,
            mechanical_identity_reservation: None,
        },
    ]
}

pub(crate) fn sw9_battery_doc(
    id: &str,
    mut mech: MechanicalConfiguration,
    at: Vec2,
    cable_exit: Vec2,
) -> ProjectDoc {
    use boardstudio_model::model::PartGenerator;
    mech.battery = Some(manual_battery(
        Some(2.0),
        boardstudio_model::model::Vec3 {
            x: 24.0,
            y: 12.0,
            z: 6.0,
        },
        at,
        cable_exit,
    ));
    TestDoc::new(id)
        .board("board", &["sw9"])
        .rect_outline(
            "board",
            Vec2 { x: 70.0, y: 35.0 },
            Vec2 { x: 140.0, y: 70.0 },
        )
        .part("sw9", 95.0, 35.0)
        .with(|d| {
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

/// A manually placed, unrotated battery cell; tests override recess flags with
/// struct-update syntax when they parametrize them.
pub(crate) fn manual_battery(
    cable_width: Option<f64>,
    size: Vec3,
    at: Vec2,
    cable_exit: Vec2,
) -> MechanicalBattery {
    MechanicalBattery {
        cable_width,
        size,
        at,
        cable_exit,
        angle_deg: 0.0,
        recess_in_wedge: false,
        follow_underside: false,
        recess_in_floor: false,
        preset: None,
        placement: BatteryPlacement::Manual,
    }
}

/// Open `doc` on a fresh native runtime, as Case settings tests do before mounting.
pub(crate) fn open_test_runtime(doc: ProjectDoc) -> Rc<crate::runtime::Runtime> {
    let runtime = crate::runtime::Runtime::new().unwrap();
    runtime.open_project(doc).unwrap();
    runtime
}

/// Start a single-board `TestDoc` with a centered `size` rectangle outline on `"board"`.
pub(crate) fn rect_board_doc(id: &str, size: Vec2) -> TestDoc {
    TestDoc::new(id)
        .board("board", &[])
        .rect_outline("board", Vec2::default(), size)
}

/// A gasket architecture with default Poron compression and tuning.
pub(crate) fn gasket_architecture(
    style: GasketStyle,
    carrier: GasketCarrier,
    plate_mode: PlateMode,
    closure: CaseClosureSpec,
) -> EnclosureArchitecture {
    EnclosureArchitecture::Gasket {
        style,
        carrier,
        plate_mode,
        compression: GasketCompressionSpec::poron_default(),
        closure,
        tuning: Default::default(),
        pad: Default::default(),
        two_piece: None,
    }
}

/// A 30x20x6 mm manually placed cell with a 2 mm cable, recessed in the
/// wedge; gesture and handle tests reposition it with struct-update syntax.
pub(crate) fn standard_test_battery(at: Vec2, cable_exit: Vec2) -> MechanicalBattery {
    MechanicalBattery {
        recess_in_wedge: true,
        ..manual_battery(
            Some(2.0),
            Vec3 {
                x: 30.0,
                y: 20.0,
                z: 6.0,
            },
            at,
            cable_exit,
        )
    }
}

/// An 18 mm passing fit with solved datums for a 24x12x6 cell; proposal and
/// summary tests override bands via struct-update syntax.
pub(crate) fn battery_fit_fixture() -> BatteryFitResult {
    BatteryFitResult {
        datums: EnclosureDatums {
            pcb_top: 0.0,
            pcb_bottom: -1.6,
            plate_bottom: 1.5,
            plate_top: 3.0,
            plate_foam_z: 0.0,
            plate_foam_thickness: 1.5,
            bottom_foam_z: -8.0,
            bottom_foam_thickness: 0.0,
            battery_z: -7.8,
            battery_height: 6.0,
            battery_recessed: false,
            battery_sloped: false,
            battery_gasket_clearance: 0.0,
            floor_z: -8.0,
            bottom_z: -10.0,
            bottom_thickness: 2.0,
            parting_seam_z: 3.0,
            gasket_travel: 0.0,
        },
        underside_tilt: None,
        pose: None,
        physical_z_band: (-7.8, -1.8),
        collision_z_band: (-8.0, -1.6),
        envelope_polygon: vec![],
        keepout_polygon: vec![],
        battery_ceiling_z: -1.6,
        floor_z: -8.0,
        bottom_z: -10.0,
        deepest_bottom_z: -10.0,
        enclosure_top_z: 8.0,
        enclosure_height_mm: 18.0,
        recessed_in_wedge: false,
        recessed_in_floor: false,
        sloped: false,
        gasket_clearance_mm: 0.0,
        limiting_obstacles: vec![],
        findings: vec![],
        pocket_floor_stock_mm: None,
        resolved_underside_plane: None,
    }
}

/// Generic 2.2 mm-bore boss mount; ids and positions stay visible at call sites.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn boss_mount(id: &str, x: f64, y: f64) -> Mount {
    Mount {
        id: id.into(),
        at: Vec2 { x, y },
        kind: MountKind::Boss,
        hole_diameter: 2.2,
        boss_diameter: Some(4.0),
        height: None,
    }
}

/// Shared authored suspension pair plus one screw closure mount for draft seeds.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn authored_mount_config() -> MechanicalConfiguration {
    let mut config = default_mech_config("board");
    config.mounts = vec![boss_mount("s1", 20.0, 20.0), boss_mount("s2", 60.0, 40.0)];
    config.closure_mounts = Some(vec![ClosureMount::new(
        ClosureMountKind::Screw,
        boss_mount("c1", 60.0, 10.0),
    )]);
    config
}

/// Canonical board target for single-board placement fixtures.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn placement_board_target() -> MechanicalTarget {
    MechanicalTarget::Board {
        board_id: "board".into(),
    }
}

/// Rigid shell-architecture config with wide walls and no closure mounts.
pub(crate) fn rigid_shell_mech(board_id: &str) -> MechanicalConfiguration {
    let mut mech = default_mech_config(board_id);
    mech.architecture = EnclosureArchitecture::Rigid {
        integrated_plate_frame: false,
        bottom_style: MechanicalBottomStyle::Shell,
        middle_frame: false,
    };
    mech.wall_thickness = 10.0;
    mech.closure_mounts = None;
    mech
}

/// The shared discrete-magnets closure spec (3.0 x 2.1 mm, 3.0 step, 4 per half).
pub(crate) fn magnets_closure_spec(radial_clearance_mm: f64) -> CaseClosureSpec {
    CaseClosureSpec::Magnets {
        diameter_mm: 3.0,
        depth_mm: 2.1,
        step_height_mm: 3.0,
        radial_clearance_mm,
        min_per_half: 4,
    }
}

/// Left/right split-pair shell: fixed pair identity with caller mapping and features.
pub(crate) fn split_pair_shell(
    construction: SharedEnclosureSpec,
    mapping_at: Vec2,
    features: Vec<MechanicalFeature>,
) -> MechanicalMirrorPair {
    MechanicalMirrorPair {
        id: "pair".into(),
        members: ["left".into(), "right".into()],
        construction,
        mapping: Pose2 {
            at: mapping_at,
            rotation: 0.0,
        },
        construction_source: "left".into(),
        halves: None,
        features,
    }
}

/// Partner-half boss mount that blocks mirrored placement of a linked item.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn partner_blocker_mount(at: Vec2) -> Mount {
    Mount {
        boss_diameter: Some(6.0),
        height: Some(6.0),
        ..boss_mount("partner-blocker", at.x, at.y)
    }
}

/// Manually placed `w × h × t` battery cell with a 2 mm cable.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn manual_cell(w: f64, h: f64, t: f64, at: Vec2, cable_exit: Vec2) -> MechanicalBattery {
    manual_battery(Some(2.0), Vec3 { x: w, y: h, z: t }, at, cable_exit)
}

/// SW9 + rigid-shell battery doc; dimensions and cable exits stay at call sites.
pub(crate) fn sw9_rigid_battery_doc(id: &str, at: Vec2, cable_exit: Vec2) -> ProjectDoc {
    sw9_battery_doc(id, rigid_shell_mech("board"), at, cable_exit)
}

/// Suspension-collection placement item sharing the standard boss geometry.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn suspension_mount_item(id: &str, x: f64, y: f64) -> PlacementItem {
    PlacementItem::Mount {
        mount: boss_mount(id, x, y),
        collection: MountCollection::Suspension,
    }
}

/// Closure-collection placement item sharing the standard boss geometry.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn closure_mount_item(id: &str, x: f64, y: f64) -> PlacementItem {
    PlacementItem::Mount {
        mount: boss_mount(id, x, y),
        collection: MountCollection::Closure,
    }
}

/// An 18 mm vertical section through the cell and SW9; panel tests override
/// the clearance gap and height deltas via struct-update syntax.
pub(crate) fn battery_section_fixture() -> BatteryVerticalSection {
    BatteryVerticalSection {
        cut_line: SectionCutLine {
            origin: Vec2 { x: 35.0, y: 25.0 },
            direction: Vec2 { x: 1.0, y: 0.0 },
            start_s_mm: -15.0,
            end_s_mm: 15.0,
            target_label: Some("SW9".to_owned()),
        },
        is_schematic: false,
        schematic_reason: None,
        pcb_spans: vec![(-20.0, 20.0)],
        pcb_z_band: (-1.6, 0.0),
        battery_outline_sz: vec![],
        battery_z_band: (-7.8, -1.8),
        cable_spans_sz: vec![],
        clearance_gap_mm: Some(0.2),
        inner_floor_z: -8.0,
        accepted_floor_z: Some(-8.0),
        deepest_bottom_z: -10.0,
        outer_bottom_profile_sz: vec![(-20.0, -10.0), (20.0, -10.0)],
        pocket_floor_profile_sz: None,
        sandwich_layers: vec![],
        enclosure_top_z: 8.0,
        enclosure_height_mm: 18.0,
        accepted_enclosure_height_mm: Some(18.0),
        height_delta_mm: Some(0.0),
        max_height_mm: None,
        obstacles: vec![],
        off_cut_obstacles: vec![],
        text_summary: vec![],
    }
}
