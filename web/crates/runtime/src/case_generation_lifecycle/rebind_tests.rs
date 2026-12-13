use super::{CadScene, CaseSceneFidelity, current_cad_scene, physical_case_fingerprint};
use crate::runtime::Runtime;
use boardstudio_application::{AcceptedSnapshot, Scope};
use boardstudio_model::model::{
    Asset, Board, BoardReference, EditOperation, Pose2, PreparedCaseAssemblyIR, ProjectDoc, Vec2,
};
use boardstudio_web_host::cad_jobs::CadResult;
use std::{rc::Rc, sync::Arc};

fn runtime_with_scene(fidelity: CaseSceneFidelity) -> (Rc<Runtime>, Scope, Rc<CadScene>) {
    let runtime = Runtime::new().unwrap();
    let mut document = ProjectDoc::empty("cad-rebind", "CAD rebind");
    document.boards.push(board("first-board"));
    document.boards.push(board("other-board"));
    runtime
        .open_project(document)
        .expect("the Case project can open");
    let accepted = runtime
        .model()
        .accepted
        .expect("the Case project is accepted");
    let scope = runtime
        .scope()
        .expect("the accepted Case project has a scope");
    let fingerprint = physical_case_fingerprint(&accepted, &scope)
        .expect("the accepted board fixture has physical inputs");
    let scene = Rc::new(CadScene {
        scope: scope.clone(),
        token: accepted.token,
        snapshot: accepted.clone(),
        result: CadResult {
            revision: accepted.document.revision,
            ..CadResult::default()
        },
        prepared: Rc::new(PreparedCaseAssemblyIR {
            revision: accepted.document.revision,
            bodies: Vec::new(),
        }),
        physical_fingerprint: Some(fingerprint),
        mechanical: None,
        fidelity,
        contours: Rc::from([]),
    });
    (runtime, scope, scene)
}

fn board(id: &str) -> Board {
    Board {
        id: id.into(),
        name: id.into(),
        outline_ids: vec![],
        part_ids: vec![],
        net_ids: vec![],
        thickness: 1.6,
        traces: vec![],
        vias: vec![],
    }
}

/// Land an edit through the real Session: the project name changes and, when given, so
/// does the first board's thickness (a physical Case input).
fn edited(runtime: &Rc<Runtime>, board_thickness: Option<f64>) -> AcceptedSnapshot {
    let mut document = (*runtime
        .model()
        .accepted
        .expect("the Case project is accepted")
        .document)
        .clone();
    document.name.push_str(" updated");
    if let Some(thickness) = board_thickness {
        document.boards[0].thickness = thickness;
    }
    runtime
        .commit(
            "rebind edit",
            boardstudio_application::EditResolver::new("rebind edit", move |_| {
                boardstudio_application::Resolution::submit(
                    vec![],
                    EditOperation::ReplaceDocument {
                        document: Box::new(document.clone()),
                    },
                )
            }),
        )
        .unwrap()
}

#[test]
fn cad_scene_rebinds_only_exact_output_with_matching_physical_inputs() {
    for (fidelity, thickness, rebind) in [
        (CaseSceneFidelity::Exact, None, true),
        (CaseSceneFidelity::FastPreview, None, false),
        (CaseSceneFidelity::Exact, Some(2.0), false),
    ] {
        let (runtime, _, original) = runtime_with_scene(fidelity);
        runtime.set_cad_scene_test(Some(original.clone()));
        let current = edited(&runtime, thickness);
        let shown = runtime
            .cad_scene()
            .expect("same-owner output remains displayable");
        if rebind {
            assert_ne!(current.token, original.token);
            assert_eq!(shown.token, current.token);
            let revision = current.document.revision;
            assert_eq!(shown.snapshot.document.revision, revision);
            assert_eq!(shown.result.revision, revision);
            assert_eq!(shown.prepared.revision, revision);
            assert!(Rc::ptr_eq(&shown, &runtime.cad_scene().unwrap()));
        } else {
            assert!(Rc::ptr_eq(&shown, &original));
            assert_eq!(shown.fidelity, fidelity);
            assert_eq!(shown.token, original.token);
            assert_eq!(
                shown.snapshot.document.revision,
                original.snapshot.document.revision
            );
        }
    }
}

#[test]
fn accepted_board_reference_placement_and_enabled_state_change_case_fingerprint() {
    let (_, scope, original) = runtime_with_scene(CaseSceneFidelity::Exact);
    let mut baseline = original.snapshot.clone();
    let document = Arc::make_mut(&mut baseline.document);
    document.assets.push(Asset {
        id: "pcb-source".into(),
        name: "source.kicad_pcb".into(),
        media_type: "application/vnd.kicad.pcb".into(),
        sha256: "0".repeat(64),
        license: None,
        source: None,
    });
    let reference = BoardReference {
        id: "imported-pcb".into(),
        board_id: scope.board_id.clone(),
        asset_id: "pcb-source".into(),
        enabled: true,
        pose: Pose2 {
            at: Vec2::default(),
            rotation: 0.0,
        },
        elevation: 0.0,
        model_assets: Default::default(),
    };
    document.board_references.push(reference.clone());
    let fingerprint = physical_case_fingerprint(&baseline, &scope).unwrap();
    for changed in [
        BoardReference {
            pose: Pose2 {
                at: Vec2 { x: 11.0, y: 3.0 },
                rotation: 15.0,
            },
            ..reference.clone()
        },
        BoardReference {
            enabled: false,
            ..reference.clone()
        },
        BoardReference {
            elevation: 2.0,
            ..reference
        },
    ] {
        let field = format!("{changed:?}");
        let mut edited = baseline.clone();
        Arc::make_mut(&mut edited.document).board_references[0] = changed;
        assert_ne!(
            physical_case_fingerprint(&edited, &scope).unwrap(),
            fingerprint,
            "{field}"
        );
    }
}

#[test]
fn cad_scene_rebinds_scope_epoch_on_same_token_round_trip() {
    // Case (epoch 1) -> another tab -> Case (epoch 3), same accepted token:
    // the retained scene must come back carrying the current scope so
    // strict `scope ==` consumers keep accepting it.
    let (_runtime, scope, original) = runtime_with_scene(CaseSceneFidelity::Exact);
    let accepted = original.snapshot.clone();
    let mut cached = Some(original.clone());
    let returned = Scope {
        scope_epoch: scope.scope_epoch + 2,
        ..scope.clone()
    };
    let shown = current_cad_scene(&mut cached, &returned, &accepted).unwrap();
    assert_eq!(shown.scope, returned);
    assert_eq!(shown.token, accepted.token);
    // The rebound scene is now the cached one and stays stable.
    assert!(Rc::ptr_eq(
        &shown,
        &current_cad_scene(&mut cached, &returned, &accepted).unwrap()
    ));
}

#[test]
fn cad_scene_retires_old_scope_instead_of_rebinding_across_physical_owner() {
    let (runtime, scope, original) = runtime_with_scene(CaseSceneFidelity::Exact);
    let current = edited(&runtime, None);
    let mut cached = Some(original);
    assert!(current_cad_scene(&mut cached, &scope, &current).is_some());
    let changed_scope = Scope {
        board_id: "other-board".into(),
        ..scope
    };
    assert!(current_cad_scene(&mut cached, &changed_scope, &current).is_none());
}
