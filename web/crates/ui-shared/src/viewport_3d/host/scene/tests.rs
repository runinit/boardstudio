use super::case_projection::WARM_BASE_SCENE;
use super::*;
use boardstudio_model::model::{ExplosionGroup, PreparedCaseAssemblyIR, Vec2};
use boardstudio_web_host::cad_jobs::{CadBodyMesh, CadResult};
use boardstudio_web_host::renderer_host::CaseSceneBase;
use boardstudio_web_runtime::captured_case::resolved_mechanical_cached;
use boardstudio_web_runtime::case_generation_lifecycle::CaseSceneFidelity;
use boardstudio_web_runtime::test_support::{TestDoc, default_mech_config, new_native_runtime};

fn draft_case() -> (Rc<Runtime>, ViewerIdentity, Rc<CadScene>) {
    let runtime = new_native_runtime();
    let document = TestDoc::new("draft-renderer")
        .part("switch", 20., 20.)
        .board("board", &["switch"])
        .rect_outline("board", Vec2::default(), Vec2 { x: 80., y: 60. })
        .with(|doc| doc.mechanical = Some(default_mech_config("board")))
        .build();
    runtime.open_project(document).unwrap();
    let scope = runtime.scope().unwrap();
    let snapshot = runtime.model().accepted.unwrap();
    let revision = snapshot.document.revision;
    let identity = ViewerIdentity {
        scope: scope.clone(),
        snapshot_token: snapshot.token,
        revision,
        renderer_sequence: 1,
    };
    let (assembly, _) = resolved_mechanical_cached(&snapshot, &scope).unwrap();
    let mut assembly = (*assembly).clone();
    let body = &mut assembly.case.bodies[0].body;
    body.explosion_group = Some(ExplosionGroup::LowerGasket);
    let body_id = body.id.clone();
    let draft = Rc::new(CadScene {
        scope,
        token: snapshot.token,
        contours: snapshot.scene.board_contours[0].contours.clone().into(),
        snapshot,
        result: CadResult {
            revision,
            bodies: vec![CadBodyMesh {
                id: body_id.clone(),
                name: body.name.clone(),
                positions: vec![0., 0., 1., 1., 0., 1., 0., 1., 1.].into(),
                normals: vec![0., 0., 1., 0., 0., 1., 0., 0., 1.].into(),
                edge_starts: None,
                edge_ends: None,
            }],
            ..CadResult::default()
        },
        prepared: Rc::new(PreparedCaseAssemblyIR {
            revision,
            bodies: Vec::new(),
        }),
        physical_fingerprint: None,
        mechanical: Some(Rc::new(assembly)),
        fidelity: CaseSceneFidelity::FastPreview,
    });
    (runtime, identity, draft)
}

fn case_source(scene: Rc<CadScene>, preview: Option<Rc<NativePreviewSnapshot>>) -> ViewportSource {
    ViewportSource::Case(CaseViewerSource {
        scene: Some(scene),
        is_parametric_overlay: false,
        preview,
        toolbar_extra: None,
        edit_labels: Vec::new(),
        edit_mode: None,
        exact_scene: None,
        handles: Vec::new(),
        handle_preview: None,
        gesture_message: None,
        selected_reference: None,
    })
}

#[test]
fn accepted_pcb_moves_procedural_parts_while_mechanical_bodies_stay_retained() {
    use boardstudio_application::Resolution;
    use boardstudio_model::model::{EditOperation, Position};
    use boardstudio_web_runtime::test_support::block_on;

    let (runtime, identity, draft) = draft_case();
    let mut historical = (*draft).clone();
    historical.fidelity = CaseSceneFidelity::Exact;
    let historical = Rc::new(historical);
    let old_source = case_source(historical.clone(), None);
    let old = project_source(
        &old_source,
        &identity,
        SceneProjectionInput {
            theme: "dark",
            board_style: "pcb",
            preview: None,
            model_rows: None,
            keycaps_preview: None,
            warm_scene_key: None,
            companion: None,
        },
    )
    .unwrap();

    let accepted = runtime
        .commit_with("Move switch", |_| {
            Resolution::submit(
                vec!["switch".into()],
                EditOperation::MoveParts {
                    positions: vec![Position {
                        id: "switch".into(),
                        at: Vec2 { x: 24., y: 20. },
                    }],
                },
            )
        })
        .unwrap();
    block_on(runtime.prepare_native_case_preview(
        identity.scope.clone(),
        accepted.token,
        accepted.document.revision,
    ))
    .unwrap();
    let preview = runtime.native_case_preview().unwrap();
    let source = case_source(historical.clone(), Some(preview.clone()));
    let next = project_source(
        &source,
        &identity,
        SceneProjectionInput {
            theme: "dark",
            board_style: "pcb",
            preview: Some(&preview),
            model_rows: None,
            keycaps_preview: None,
            warm_scene_key: None,
            companion: None,
        },
    )
    .unwrap();
    let positions = |scene: &ProjectedScenePayload, id| {
        scene
            .meshes
            .bodies
            .iter()
            .find(|body| body.id == id)
            .unwrap()
            .positions
            .clone()
    };
    assert!(Rc::ptr_eq(
        &positions(&old, historical.result.bodies[0].id.as_str()),
        &positions(&next, historical.result.bodies[0].id.as_str())
    ));
    let old_part = positions(&old, "switch");
    let new_part = positions(&next, "switch");
    assert_eq!(old_part.len(), new_part.len());
    let (old_vertices, remainder) = old_part.as_chunks::<3>();
    assert!(remainder.is_empty());
    assert!(!old_vertices.is_empty());
    for (old, new) in old_vertices.iter().zip(new_part.as_chunks::<3>().0) {
        assert_eq!(*new, [old[0] + 4., old[1], old[2]]);
    }
}

#[test]
fn current_local_draft_projects_with_explosion_group_until_exact_arrives() {
    let (runtime, identity, draft) = draft_case();
    let body_id = &draft.result.bodies[0].id;
    let source = case_source(draft.clone(), None);
    assert!(source.is_current(&runtime));
    let payload = project_source(
        &source,
        &identity,
        SceneProjectionInput {
            theme: "dark",
            board_style: "pcb",
            preview: None,
            model_rows: None,
            keycaps_preview: None,
            warm_scene_key: None,
            companion: None,
        },
    )
    .unwrap();
    let mesh = payload
        .meshes
        .bodies
        .iter()
        .find(|mesh| &mesh.id == body_id)
        .unwrap();
    assert_eq!(mesh.explosion_group.as_deref(), Some("lower-gasket"));
    assert_eq!(payload.input["keepCamera"], true);

    let viewer = (&identity.scope, identity.snapshot_token, identity.revision);
    assert!(warm_scene_key(&source, viewer, "dark", "pcb", None, None, None).is_none());

    let exact = Rc::new(CadScene {
        fidelity: CaseSceneFidelity::Exact,
        ..(*draft).clone()
    });
    runtime.set_cad_scene_test(Some(exact.clone()));
    assert!(!source.is_current(&runtime));
    let ViewportSource::Case(mut case) = source else {
        unreachable!()
    };
    // Only a scrub over this exact base may replace it with an unkeyed frame.
    case.exact_scene = Some(exact.clone());
    assert!(!ViewportSource::Case(case.clone()).is_current(&runtime));
    case.is_parametric_overlay = true;
    let overlay = ViewportSource::Case(case.clone());
    assert!(overlay.is_current(&runtime));
    assert!(warm_scene_key(&overlay, viewer, "dark", "pcb", None, None, None).is_none());
    let exact = Rc::new((*exact).clone());
    runtime.set_cad_scene_test(Some(exact.clone()));
    assert!(!overlay.is_current(&runtime));

    case.is_parametric_overlay = false;
    case.exact_scene = Some(exact.clone());
    case.scene = Some(exact);
    let source = ViewportSource::Case(case);
    let key = warm_scene_key(&source, viewer, "dark", "pcb", None, None, None);
    assert!(key.is_some());
    let first = warm_projection(key.clone(), |key| {
        project_source(
            &source,
            &identity,
            SceneProjectionInput {
                theme: "dark",
                board_style: "pcb",
                preview: None,
                model_rows: None,
                keycaps_preview: None,
                warm_scene_key: key,
                companion: None,
            },
        )
    })
    .unwrap();
    let warm = warm_projection(key, |_| panic!("exact Case remount reprojected")).unwrap();
    assert!(Rc::ptr_eq(&first, &warm));
    crate::viewport_3d::clear_warm_projection_cache();
}

#[test]
fn warm_key_survives_scope_epoch_round_trip() {
    // Tab round trip: the runtime rebinds the retained scene into a
    // fresh `Rc<CadScene>` at a newer `scope_epoch`, sharing the
    // `prepared` payload. The warm key must stay equal so the remount
    // hits the projection cache instead of rebuilding the payload.
    let (_runtime, identity, draft) = draft_case();
    let exact = Rc::new(CadScene {
        fidelity: CaseSceneFidelity::Exact,
        ..(*draft).clone()
    });
    let source = case_source(exact.clone(), None);
    let viewer = (&identity.scope, identity.snapshot_token, identity.revision);
    let key = warm_scene_key(&source, viewer, "dark", "pcb", None, None, None).unwrap();
    let first = warm_projection(Some(key.clone()), |key| {
        project_source(
            &source,
            &identity,
            SceneProjectionInput {
                theme: "dark",
                board_style: "pcb",
                preview: None,
                model_rows: None,
                keycaps_preview: None,
                warm_scene_key: key,
                companion: None,
            },
        )
    })
    .unwrap();

    let mut returned_scope = identity.scope.clone();
    returned_scope.scope_epoch += 2;
    let rebound = Rc::new(CadScene {
        scope: returned_scope.clone(),
        ..(*exact).clone()
    });
    assert!(Rc::ptr_eq(&rebound.prepared, &exact.prepared));
    let source = case_source(rebound, None);
    let viewer = (&returned_scope, identity.snapshot_token, identity.revision);
    let key_after = warm_scene_key(&source, viewer, "dark", "pcb", None, None, None).unwrap();
    assert!(key == key_after, "warm key changed across scope_epoch bump");
    let warm = warm_projection(Some(key_after), |_| panic!("round trip reprojected")).unwrap();
    assert!(Rc::ptr_eq(&first, &warm));
    crate::viewport_3d::clear_warm_projection_cache();
}
#[test]
fn case_base_reuses_board_and_meshes_until_inputs_change_or_cache_clears() {
    use boardstudio_model::model::{PcbPreview, PcbSurface};
    use boardstudio_web_runtime::{
        case_preview::capture_native_preview,
        model_delivery::{DeliveredModel, ValidatedMesh},
    };

    let (_, identity, draft) = draft_case();
    let mut exact = (*draft).clone();
    exact.fidelity = CaseSceneFidelity::Exact;
    let mut other = exact.result.bodies[0].clone();
    other.id = "top-test".into();
    exact.result.bodies.push(other);
    let mut edited = exact.clone();
    edited.result.bodies[0].positions = edited.result.bodies[0].positions[..2]
        .iter()
        .chain([edited.result.bodies[0].positions[2] + 0.5].iter())
        .chain(edited.result.bodies[0].positions[3..].iter())
        .copied()
        .collect();

    let capture =
        capture_native_preview(&exact.snapshot, &identity.scope, 1, "pcb-test".into()).unwrap();
    let preview = Rc::new(NativePreviewSnapshot {
        content_fingerprint: capture.content_fingerprint,
        lease: capture.lease,
        owner: capture.owner,
        inputs: capture.inputs,
        path_assets: capture.path_assets,
        pcb: Rc::new(CaseSceneBase::new(
            PcbPreview {
                revision: identity.revision,
                thickness: 1.6,
                contours: exact.contours.to_vec(),
                surfaces: vec![PcbSurface {
                    layer: "F.SilkS".into(),
                    points: vec![Vec2 { x: 1., y: 2. }, Vec2 { x: 3., y: 4. }],
                    width: 0.2,
                    filled: false,
                    text: String::new(),
                    rotation: 0.,
                    text_size: 0.,
                }],
                holes: Vec::new(),
                models: Vec::new(),
                diagnostics: Vec::new(),
            },
            capture.contours,
            None,
        )),
    });
    let source = case_source(Rc::new(exact), Some(preview.clone()));
    let edited_source = case_source(Rc::new(edited), Some(preview.clone()));
    let rows = ModelDeliveryRows {
        delivered: vec![DeliveredModel {
            id: "model-test".into(),
            matrix: None,
            mesh: Rc::new(ValidatedMesh {
                positions: Rc::from([0_f32; 9].as_slice()),
                normals: Rc::from([0_f32; 9].as_slice()),
                colors: None,
                step_bounds: None,
                vendor_step: None,
            }),
        }],
        ..ModelDeliveryRows::default()
    };
    let project = |source: &ViewportSource,
                   theme,
                   preview: &NativePreviewSnapshot,
                   rows: &ModelDeliveryRows| {
        let viewer = (&identity.scope, identity.snapshot_token, identity.revision);
        let key = warm_scene_key(source, viewer, theme, "pcb", Some(rows), None, None);
        warm_projection(key, |key| {
            project_source(
                source,
                &identity,
                SceneProjectionInput {
                    theme,
                    board_style: "pcb",
                    preview: Some(preview),
                    model_rows: Some(rows),
                    keycaps_preview: None,
                    warm_scene_key: key,
                    companion: None,
                },
            )
        })
        .unwrap()
    };
    let first = project(&source, "dark", &preview, &rows);
    let second = project(&edited_source, "dark", &preview, &rows);
    assert_ne!(first.meshes.body_hashes[0], second.meshes.body_hashes[0]);
    assert_eq!(first.meshes.body_hashes[1], second.meshes.body_hashes[1]);
    let packet = first.meshes.base_scene.as_ref().unwrap();
    assert!(Rc::ptr_eq(
        packet,
        second.meshes.base_scene.as_ref().unwrap()
    ));
    assert_eq!(packet.preview().surfaces[0].layer, "F.SilkS");
    assert!(Rc::ptr_eq(
        &first.meshes.bodies[2].positions,
        &second.meshes.bodies[2].positions
    ));

    let light = project(&source, "light", &preview, &rows);
    assert!(Rc::ptr_eq(
        packet,
        light.meshes.base_scene.as_ref().unwrap()
    ));

    let mut new_preview = (*preview).clone();
    new_preview.content_fingerprint[0] ^= 1;
    let mut changed_pcb = preview.pcb.preview().clone();
    changed_pcb.surfaces[0].width += 0.1;
    new_preview.pcb = Rc::new(CaseSceneBase::new(
        changed_pcb,
        preview.pcb.contours().to_vec(),
        None,
    ));
    let new_preview = Rc::new(new_preview);
    let new_preview_source = if let ViewportSource::Case(case) = &source {
        case_source(
            case.scene.as_ref().unwrap().clone(),
            Some(new_preview.clone()),
        )
    } else {
        unreachable!()
    };
    let changed_preview = project(&new_preview_source, "dark", &new_preview, &rows);
    assert_eq!(
        changed_preview
            .meshes
            .base_scene
            .as_ref()
            .unwrap()
            .preview()
            .surfaces[0]
            .width,
        0.2 + 0.1
    );

    let mut new_rows = rows.clone();
    new_rows.delivered[0].mesh = Rc::new((*rows.delivered[0].mesh).clone());
    let changed_model = project(&source, "dark", &preview, &new_rows);
    assert!(Rc::ptr_eq(
        packet,
        changed_model.meshes.base_scene.as_ref().unwrap()
    ));

    assert!(WARM_BASE_SCENE.with(|slot| slot.borrow().upgrade().is_some()));
    crate::viewport_3d::clear_warm_projection_cache();
    assert!(WARM_BASE_SCENE.with(|slot| slot.borrow().upgrade().is_none()));
}

#[test]
fn project_case_emits_battery_body_and_invalidates_warm_key() {
    use crate::viewport_3d::battery_mesh::{BATTERY_MESH_ID, build_battery_mesh};

    let (_runtime, identity, draft) = draft_case();
    let viewer = (&identity.scope, identity.snapshot_token, identity.revision);
    let battery = boardstudio_model::model::MechanicalBattery {
        cable_width: Some(2.0),
        size: boardstudio_model::model::Vec3 {
            x: 30.0,
            y: 12.0,
            z: 3.0,
        },
        at: boardstudio_model::model::Vec2 { x: -34.0, y: 10.0 },
        cable_exit: boardstudio_model::model::Vec2 { x: -17.0, y: 10.0 },
        angle_deg: 0.0,
        recess_in_wedge: true,
        follow_underside: false,
        recess_in_floor: false,
        preset: Some("301230".into()),
        placement: boardstudio_model::model::BatteryPlacement::Manual,
    };
    let without_battery = Rc::new(CadScene {
        fidelity: CaseSceneFidelity::Exact,
        ..(*draft).clone()
    });
    let mut assembly =
        serde_json::from_value::<boardstudio_model::model::MechanicalAssembly>(json!({
            "revision": 1,
            "case": { "revision": 1, "bodies": [] },
            "stack": [{ "id": "battery", "z": -4.6, "thickness": 3.0 }],
            "suggestedMounts": [],
            "nominalPlateContours": [],
            "plateContours": [],
            "diagnostics": []
        }))
        .unwrap();
    assembly.battery = Some(battery.clone());
    let with_battery = Rc::new(CadScene {
        fidelity: CaseSceneFidelity::Exact,
        mechanical: Some(Rc::new(assembly)),
        ..(*draft).clone()
    });

    let source_without = case_source(without_battery, None);
    let source_with = case_source(with_battery, None);
    let key_without =
        warm_scene_key(&source_without, viewer, "dark", "pcb", None, None, None).unwrap();
    let key_with = warm_scene_key(&source_with, viewer, "dark", "pcb", None, None, None).unwrap();
    assert!(
        key_without != key_with,
        "adding a battery must invalidate the warm scene key"
    );

    let payload = project_source(
        &source_with,
        &identity,
        SceneProjectionInput {
            theme: "dark",
            board_style: "pcb",
            preview: None,
            model_rows: None,
            keycaps_preview: None,
            warm_scene_key: None,
            companion: None,
        },
    )
    .unwrap();
    assert!(payload.input.get("battery").is_none());
    let idx = payload
        .meshes
        .bodies
        .iter()
        .position(|body| body.id == BATTERY_MESH_ID)
        .expect("battery body must be emitted in meshes.bodies");
    let expected = build_battery_mesh(&battery, -3.1, None, [0.76, 0.43, 0.24, 1.0]).unwrap();
    let entry = &payload.meshes.bodies[idx];
    assert_eq!(entry.explosion_group.as_deref(), Some(BATTERY_MESH_ID));
    assert_eq!(entry.color, None);
    assert_eq!(entry.positions.as_ref(), expected.positions.as_ref());
    assert_eq!(entry.normals.as_ref(), expected.normals.as_ref());
    assert_eq!(entry.colors.as_deref(), expected.colors.as_deref());
    assert_eq!(
        payload.meshes.body_hashes.len(),
        payload.meshes.bodies.len()
    );
    assert!(payload.meshes.body_hashes[idx].is_some());
    assert!(
        payload
            .layers
            .iter()
            .any(|(id, label)| id == "battery" && label == "Battery"),
        "battery layer must be marked available in projected Case layers: {:?}",
        payload.layers
    );
    crate::viewport_3d::clear_warm_projection_cache();
}

fn battery_scene_with_yaw(draft: &CadScene, angle_deg: f64) -> Rc<CadScene> {
    battery_scene_with(draft, angle_deg, None)
}

fn battery_scene_with(
    draft: &CadScene,
    angle_deg: f64,
    battery_pose: Option<boardstudio_model::model::Pose3>,
) -> Rc<CadScene> {
    let battery = boardstudio_model::model::MechanicalBattery {
        cable_width: Some(2.0),
        size: boardstudio_model::model::Vec3 {
            x: 30.0,
            y: 12.0,
            z: 3.0,
        },
        at: boardstudio_model::model::Vec2 { x: -34.0, y: 10.0 },
        cable_exit: boardstudio_model::model::Vec2 { x: -17.0, y: 10.0 },
        angle_deg,
        recess_in_wedge: true,
        follow_underside: false,
        recess_in_floor: false,
        preset: Some("301230".into()),
        placement: boardstudio_model::model::BatteryPlacement::Manual,
    };
    let mut assembly =
        serde_json::from_value::<boardstudio_model::model::MechanicalAssembly>(json!({
            "revision": 1,
            "case": { "revision": 1, "bodies": [] },
            "stack": [{ "id": "battery", "z": -4.6, "thickness": 3.0 }],
            "suggestedMounts": [],
            "nominalPlateContours": [],
            "plateContours": [],
            "diagnostics": []
        }))
        .unwrap();
    assembly.battery = Some(battery);
    assembly.battery_pose = battery_pose;
    Rc::new(CadScene {
        fidelity: CaseSceneFidelity::Exact,
        mechanical: Some(Rc::new(assembly)),
        ..draft.clone()
    })
}

#[test]
fn project_case_carries_battery_yaw_through_primary_and_mirrored_companion() {
    let (_runtime, identity, draft) = draft_case();
    let scene_zero = battery_scene_with_yaw(&draft, 0.0);
    let scene = battery_scene_with_yaw(&draft, 45.0);
    let source_zero = case_source(scene_zero, None);
    let source = case_source(scene.clone(), None);

    let mut right_scope = identity.scope.clone();
    right_scope.instance_id = Some("right".to_owned());
    let mirror =
        HalfSceneIdentity::mirror_x_pose("right", right_scope.board_id.clone(), 0.0, 0.0, 0.0);
    let companion = CompanionHalfSource {
        identity: mirror,
        scope: right_scope,
        scene: Some(scene),
        preview: None,
        model_rows: None,
        keycaps_preview: None,
    };

    let unrotated = project_source(
        &source_zero,
        &identity,
        SceneProjectionInput {
            theme: "dark",
            board_style: "pcb",
            preview: None,
            model_rows: None,
            keycaps_preview: None,
            warm_scene_key: None,
            companion: None,
        },
    )
    .unwrap();
    let payload = project_source(
        &source,
        &identity,
        SceneProjectionInput {
            theme: "dark",
            board_style: "pcb",
            preview: None,
            model_rows: None,
            keycaps_preview: None,
            warm_scene_key: None,
            companion: Some(&companion),
        },
    )
    .unwrap();

    assert!(payload.input.get("battery").is_none());
    assert!(payload.input["halves"][0].get("battery").is_none());
    let zero_bat = unrotated
        .meshes
        .bodies
        .iter()
        .find(|body| body.id == "battery")
        .unwrap();
    let primary_bat = payload
        .meshes
        .bodies
        .iter()
        .find(|body| body.id == "battery")
        .unwrap();
    let companion_bat = payload.meshes.halves[0]
        .meshes
        .bodies
        .iter()
        .find(|body| body.id == "battery")
        .unwrap();
    assert_ne!(primary_bat.positions.as_ref(), zero_bat.positions.as_ref());
    assert_eq!(
        primary_bat.positions.as_ref(),
        companion_bat.positions.as_ref()
    );
    assert_eq!(companion_bat.explosion_group.as_deref(), Some("battery"));
    crate::viewport_3d::clear_warm_projection_cache();
}

#[test]
fn project_case_builds_flat_and_sloped_battery_bodies_without_header_entry() {
    use crate::viewport_3d::battery_mesh::build_battery_mesh;

    let (_runtime, identity, draft) = draft_case();
    let project = |scene: Rc<CadScene>| {
        project_source(
            &case_source(scene, None),
            &identity,
            SceneProjectionInput {
                theme: "dark",
                board_style: "pcb",
                preview: None,
                model_rows: None,
                keycaps_preview: None,
                warm_scene_key: None,
                companion: None,
            },
        )
        .unwrap()
    };

    let flat_scene = battery_scene_with(&draft, 0.0, None);
    let flat_battery = flat_scene
        .mechanical
        .as_ref()
        .unwrap()
        .battery
        .as_ref()
        .unwrap()
        .clone();
    let flat = project(flat_scene);
    assert!(flat.input.get("battery").is_none());
    let flat_entry = flat
        .meshes
        .bodies
        .iter()
        .find(|body| body.id == "battery")
        .expect("flat battery body");
    assert_eq!(
        flat_entry.positions.as_ref(),
        build_battery_mesh(&flat_battery, -3.1, None, [0.76, 0.43, 0.24, 1.0])
            .unwrap()
            .positions
            .as_ref()
    );

    // Sloped cells use the exact `Pose3` frame and ignore stack `z_center`.
    let pose = boardstudio_model::model::Pose3 {
        origin: boardstudio_model::model::Vec3 {
            x: 1.0,
            y: 2.0,
            z: 3.0,
        },
        x_axis: boardstudio_model::model::Vec3 {
            x: 1.0,
            y: 0.0,
            z: 0.0,
        },
        y_axis: boardstudio_model::model::Vec3 {
            x: 0.0,
            y: 0.6,
            z: 0.8,
        },
        z_axis: boardstudio_model::model::Vec3 {
            x: 0.0,
            y: -0.8,
            z: 0.6,
        },
    };
    let posed = project(battery_scene_with(&draft, 0.0, Some(pose)));
    assert!(posed.input.get("battery").is_none());
    let posed_entry = posed
        .meshes
        .bodies
        .iter()
        .find(|body| body.id == "battery")
        .expect("posed battery body");
    assert_eq!(
        posed_entry.positions.as_ref(),
        build_battery_mesh(&flat_battery, 99.0, Some(pose), [0.76, 0.43, 0.24, 1.0])
            .unwrap()
            .positions
            .as_ref()
    );
    assert_ne!(
        posed_entry.positions.as_ref(),
        flat_entry.positions.as_ref()
    );
    crate::viewport_3d::clear_warm_projection_cache();
}

#[test]
fn two_half_case_projects_stable_companion_identity_and_retains_warm_base_across_scope_switches() {
    let (_runtime, identity, draft) = draft_case();
    let exact = Rc::new(CadScene {
        fidelity: CaseSceneFidelity::Exact,
        ..(*draft).clone()
    });
    let source = case_source(exact.clone(), None);
    let viewer = (&identity.scope, identity.snapshot_token, identity.revision);

    // Single-board projection stays unchanged when no companion is attached.
    let single_key = warm_scene_key(&source, viewer, "dark", "pcb", None, None, None).unwrap();
    let single = warm_projection(Some(single_key.clone()), |warm_scene_key| {
        project_source(
            &source,
            &identity,
            SceneProjectionInput {
                theme: "dark",
                board_style: "pcb",
                preview: None,
                model_rows: None,
                keycaps_preview: None,
                warm_scene_key,
                companion: None,
            },
        )
    })
    .unwrap();
    assert!(single.meshes.halves.is_empty());
    assert!(single.input["halves"].is_null());
    assert_eq!(single.input["assemblyRoles"]["pcb"], "pcb");

    // Scope switch: instance_id None -> Some("left") -> Some("right") -> None
    // must keep base entries warm inside WARM_BASE_SCENE LRU without evicting.
    let mut left_scope = identity.scope.clone();
    left_scope.instance_id = Some("left".to_owned());
    let mut right_scope = identity.scope.clone();
    right_scope.instance_id = Some("right".to_owned());

    let left_identity = ViewerIdentity {
        scope: left_scope.clone(),
        ..identity.clone()
    };
    let _left_payload = warm_projection(
        warm_scene_key(
            &source,
            (&left_scope, identity.snapshot_token, identity.revision),
            "dark",
            "pcb",
            None,
            None,
            None,
        ),
        |warm_scene_key| {
            project_source(
                &source,
                &left_identity,
                SceneProjectionInput {
                    theme: "dark",
                    board_style: "pcb",
                    preview: None,
                    model_rows: None,
                    keycaps_preview: None,
                    warm_scene_key,
                    companion: None,
                },
            )
        },
    )
    .unwrap();

    let right_identity = ViewerIdentity {
        scope: right_scope.clone(),
        ..identity.clone()
    };
    let _right_payload = warm_projection(
        warm_scene_key(
            &source,
            (&right_scope, identity.snapshot_token, identity.revision),
            "dark",
            "pcb",
            None,
            None,
            None,
        ),
        |warm_scene_key| {
            project_source(
                &source,
                &right_identity,
                SceneProjectionInput {
                    theme: "dark",
                    board_style: "pcb",
                    preview: None,
                    model_rows: None,
                    keycaps_preview: None,
                    warm_scene_key,
                    companion: None,
                },
            )
        },
    )
    .unwrap();

    // Projecting again directly (bypassing WARM_PROJECTION_CACHE) for `None` scope
    // still hits WARM_BASE_SCENE LRU and shares the exact same base mesh Rc buffers!
    let direct_recheck = project_source(
        &source,
        &identity,
        SceneProjectionInput {
            theme: "dark",
            board_style: "pcb",
            preview: None,
            model_rows: None,
            keycaps_preview: None,
            warm_scene_key: None,
            companion: None,
        },
    )
    .unwrap();
    assert!(Rc::ptr_eq(
        &single.meshes.bodies[2].positions,
        &direct_recheck.meshes.bodies[2].positions
    ));

    // Now project a two-half assembly (left primary + mirrored/translated right companion).
    let comp_identity = HalfSceneIdentity::rigid_pose(
        "right",
        right_scope.board_id.clone(),
        140.0,
        10.0,
        0.0,
        15.0,
    );
    let companion = CompanionHalfSource {
        identity: comp_identity.clone(),
        scope: right_scope.clone(),
        scene: Some(exact.clone()),
        preview: None,
        model_rows: None,
        keycaps_preview: None,
    };
    let two_half_key =
        warm_scene_key(&source, viewer, "dark", "pcb", None, None, Some(&companion)).unwrap();
    assert!(two_half_key != single_key);

    let two_half = warm_projection(Some(two_half_key), |warm_scene_key| {
        project_source(
            &source,
            &identity,
            SceneProjectionInput {
                theme: "dark",
                board_style: "pcb",
                preview: None,
                model_rows: None,
                keycaps_preview: None,
                warm_scene_key,
                companion: Some(&companion),
            },
        )
    })
    .unwrap();
    assert_eq!(two_half.meshes.halves.len(), 1);
    let half = &two_half.meshes.halves[0];
    assert_eq!(half.half_id, "right");
    assert!(!half.mirrored);
    assert_eq!(half.transform, comp_identity.transform_f32());
    assert_eq!(half.meshes.bodies.len(), single.meshes.bodies.len());
    assert_eq!(half_object_id("right", "top-shell"), "half:right:top-shell");
    assert!(
        two_half.input["halves"]
            .as_array()
            .is_some_and(|h| h.len() == 1)
    );
    assert!(Rc::ptr_eq(
        &single.meshes.bodies[2].positions,
        &two_half.meshes.bodies[2].positions
    ));

    drop(single_key);
    crate::viewport_3d::clear_warm_projection_cache();
    assert!(WARM_BASE_SCENE.with(|slot| slot.borrow().upgrade().is_none()));
}

#[test]
fn socket_models_keep_per_instance_groups_while_sharing_cached_mesh_buffers() {
    use boardstudio_web_runtime::model_delivery::{DeliveredModel, ValidatedMesh};
    use std::collections::BTreeMap;

    // Mirrored halves share one decoded mesh allocation (cached reuse) but
    // ride distinct explosion groups per half's part mapping; a remapped
    // same-bytes source row refreshes to its own part's group.
    let mesh = Rc::new(ValidatedMesh {
        positions: Rc::from([0_f32; 9].as_slice()),
        normals: Rc::from([0_f32; 9].as_slice()),
        colors: None,
        step_bounds: None,
        vendor_step: None,
    });
    let rows = ModelDeliveryRows {
        delivered: vec![
            DeliveredModel {
                id: "U1:1".into(),
                mesh: mesh.clone(),
                matrix: None,
            },
            DeliveredModel {
                id: "mirror-U1:1".into(),
                mesh: mesh.clone(),
                matrix: None,
            },
            DeliveredModel {
                id: "U1:source".into(),
                mesh: mesh.clone(),
                matrix: None,
            },
            DeliveredModel {
                id: "SW1:source".into(),
                mesh: mesh.clone(),
                matrix: None,
            },
        ],
        ..ModelDeliveryRows::default()
    };
    let socket_groups = BTreeMap::from([
        ("U1:1".to_owned(), "mcu:left/U1".to_owned()),
        ("mirror-U1:1".to_owned(), "mcu:mirror/left/U1".to_owned()),
        ("U1:source".to_owned(), "mcu:left/U1".to_owned()),
    ]);
    let mut bodies = Vec::new();
    let mut layers = Vec::new();
    let models = model_entries(
        &mut bodies,
        &mut layers,
        Some(&rows),
        None,
        Some(&socket_groups),
    );
    assert_eq!(models.len(), 4);
    assert_eq!(
        models[0].explosion_group.as_deref(),
        Some("mcu:left/U1"),
        "primary half pins travel with their MCU"
    );
    assert_eq!(
        models[1].explosion_group.as_deref(),
        Some("mcu:mirror/left/U1"),
        "mirrored half pins travel with their own MCU despite shared buffers"
    );
    assert_eq!(
        models[2].explosion_group.as_deref(),
        Some("mcu:left/U1"),
        "socketed source controller shares its pins' group on remapped same bytes"
    );
    assert_eq!(
        models[3].explosion_group, None,
        "non-socketed sources keep no group and ride the PCB as before"
    );
    assert!(Rc::ptr_eq(&models[0].positions, &models[1].positions));
    assert!(Rc::ptr_eq(&models[0].normals, &models[1].normals));
    assert!(Rc::ptr_eq(&models[0].positions, &models[2].positions));
    assert!(bodies.is_empty(), "board models never become module bodies");
}
