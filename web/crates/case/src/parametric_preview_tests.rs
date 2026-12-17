use super::*;
use boardstudio_application::{SessionEpoch, SnapshotToken};
use boardstudio_model::model::{
    MechanicalAssembly, MechanicalBattery, MechanicalStackLayer, Pose3, PreparedCaseAssemblyIR,
    ProjectDoc, Vec2, Vec3,
};
use boardstudio_web_host::cad_jobs::{CadBodyMesh, CadResult};
use boardstudio_web_runtime::test_support::empty_scene;
use std::sync::Arc;

fn test_scope() -> Scope {
    Scope {
        session_epoch: SessionEpoch(1),
        scope_epoch: 0,
        document_id: "doc".into(),
        board_id: "main".into(),
        instance_id: None,
    }
}

fn test_snapshot(token: u64, revision: u64) -> AcceptedSnapshot {
    let mut document = ProjectDoc::empty("doc", "Doc");
    document.revision = revision;
    AcceptedSnapshot {
        token: SnapshotToken(token),
        session_epoch: SessionEpoch(1),
        document: Arc::new(document),
        scene: empty_scene(revision),
    }
}

fn test_body(id: &str, positions: &[f32]) -> CadBodyMesh {
    CadBodyMesh {
        id: id.into(),
        name: id.into(),
        positions: Rc::from(positions),
        normals: Rc::from(vec![0.0; positions.len()]),
        edge_starts: None,
        edge_ends: None,
    }
}

fn test_assembly() -> MechanicalAssembly {
    serde_json::from_value(serde_json::json!({
        "revision": 3,
        "case": { "revision": 3, "bodies": [] },
        "stack": [],
        "gasketSupports": [],
        "gasketTracks": [],
        "generatedHardware": [],
        "suggestedMounts": [],
        "nominalPlateContours": [],
        "plateContours": [],
        "diagnostics": [],
        "generationBlocked": false
    }))
    .expect("test MechanicalAssembly parses")
}

fn test_scene(snapshot: AcceptedSnapshot, bodies: Vec<CadBodyMesh>) -> CadScene {
    CadScene {
        scope: test_scope(),
        token: snapshot.token,
        snapshot,
        result: CadResult {
            bodies,
            ..Default::default()
        },
        prepared: Rc::new(PreparedCaseAssemblyIR {
            revision: 3,
            bodies: Vec::new(),
        }),
        physical_fingerprint: None,
        mechanical: Some(Rc::new(test_assembly())),
        fidelity: CaseSceneFidelity::Exact,
        contours: Rc::from([]),
    }
}

fn test_frame(base_revision: u64, bodies: Vec<CadBodyMesh>) -> ParametricPreviewFrame {
    ParametricPreviewFrame {
        scope: test_scope(),
        base_revision,
        seq: 0,
        bodies,
        battery: None,
        battery_pose: None,
        stack: Vec::new(),
        blocked: false,
        summary_diagnostic: None,
    }
}

fn v2(x: f64, y: f64) -> Vec2 {
    Vec2 { x, y }
}

fn v3(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3 { x, y, z }
}

#[test]
fn loop_arms_one_request_and_queues_latest_wins() {
    let mut loop_state = PreviewLoop::default();
    let (seq, _) = loop_state
        .begin(MechanicalPreviewPatch::WallThickness(1.5))
        .expect("idle sends");
    assert_eq!(seq, 0);
    assert!(
        loop_state
            .begin(MechanicalPreviewPatch::WallThickness(1.6))
            .is_none()
    );
    assert!(
        loop_state
            .begin(MechanicalPreviewPatch::WallThickness(1.7))
            .is_none()
    );
    match loop_state.finish(seq) {
        FinishOutcome::Drain(patch) => {
            assert_eq!(patch, MechanicalPreviewPatch::WallThickness(1.7))
        }
        outcome => panic!("queued patch must drain, got {outcome:?}"),
    }
}

#[test]
fn loop_ignores_stale_and_superseded_sequences() {
    let mut loop_state = PreviewLoop::default();
    let (first, _) = loop_state
        .begin(MechanicalPreviewPatch::Clearance(0.3))
        .expect("idle sends");
    assert_eq!(loop_state.finish(first + 99), FinishOutcome::Stale);
    assert_eq!(loop_state.finish(first), FinishOutcome::Idle);
    let (second, _) = loop_state
        .begin(MechanicalPreviewPatch::Clearance(0.4))
        .expect("idle sends");
    loop_state.cancel();
    assert_eq!(loop_state.finish(second), FinishOutcome::Stale);
}

#[test]
fn loop_sequences_are_monotonic_across_scrubs() {
    let mut loop_state = PreviewLoop::default();
    let (first, _) = loop_state
        .begin(MechanicalPreviewPatch::PlateThickness(1.5))
        .expect("idle");
    assert_eq!(loop_state.finish(first), FinishOutcome::Idle);
    let (second, _) = loop_state
        .begin(MechanicalPreviewPatch::PlateThickness(1.6))
        .expect("idle");
    assert!(second > first);
}

#[test]
fn overlay_replaces_buffers_by_id_and_keeps_settled_roles() {
    let settled_positions = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    let settled = test_scene(
        test_snapshot(7, 3),
        vec![
            test_body("bottom", &settled_positions),
            test_body("lid", &[5.0, 5.0, 5.0]),
        ],
    );
    let previewed = [0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 2.0, 0.0];
    let frame = test_frame(3, vec![test_body("bottom", &previewed)]);
    let overlay = overlay_preview_scene(&settled, &frame);
    assert_eq!(overlay.fidelity, CaseSceneFidelity::FastPreview);
    assert_eq!(overlay.token, settled.token);
    assert!(Rc::ptr_eq(&overlay.prepared, &settled.prepared));
    assert!(!Rc::ptr_eq(
        &overlay.mechanical.clone().expect("mech"),
        &settled.mechanical.clone().expect("mech")
    ));
    let body = |id: &str| {
        overlay
            .result
            .bodies
            .iter()
            .find(|b| b.id == id)
            .expect("body")
            .positions
            .clone()
    };
    assert_eq!(body("bottom")[..], previewed);
    assert_eq!(body("lid")[..], [5.0, 5.0, 5.0]);
}

#[test]
fn overlay_patches_battery_and_stack_from_the_frame() {
    let settled = test_scene(test_snapshot(7, 3), vec![test_body("bottom", &[0.0])]);
    let mut frame = test_frame(3, vec![test_body("bottom", &[1.0])]);
    frame.battery = Some(MechanicalBattery {
        preset: None,
        size: v3(50.0, 30.0, 5.0),
        angle_deg: 10.0,
        at: v2(1.0, 2.0),
        cable_exit: v2(3.0, 4.0),
        cable_width: None,
        recess_in_wedge: false,
        follow_underside: false,
        recess_in_floor: false,
        placement: boardstudio_model::model::BatteryPlacement::Manual,
    });
    frame.battery_pose = Some(Pose3 {
        origin: v3(0.0, 0.0, 1.0),
        x_axis: v3(1.0, 0.0, 0.0),
        y_axis: v3(0.0, 1.0, 0.0),
        z_axis: v3(0.0, 0.0, 1.0),
    });
    frame.stack = vec![MechanicalStackLayer {
        id: "z".into(),
        z: 0.0,
        thickness: 1.6,
    }];
    let overlay = overlay_preview_scene(&settled, &frame);
    let assembly = overlay
        .mechanical
        .clone()
        .expect("overlay carries mechanical");
    assert_eq!(assembly.battery, frame.battery);
    assert_eq!(assembly.battery_pose, frame.battery_pose);
    assert_eq!(assembly.stack, frame.stack);
    assert_eq!(assembly.revision, 3);
}
