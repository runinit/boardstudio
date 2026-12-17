//! Mechanical tests that drive the real `CoreEngine`.
//!
//! They live here, one layer above `boardstudio-core-mechanical`, so that crate's own tests do
//! not depend on the engine (a dev-dependency cycle would hold its test binary back until the
//! whole engine graph is built).

use boardstudio_core_engine::mechanical::change::{
    MagneticRailChange, MechanicalFeatureCorrespondence, MountChange, PairChange,
};
use boardstudio_core_engine::mechanical::clearance::project_owned_closure_clearance;
use boardstudio_core_engine::mechanical::{MechanicalChange, MechanicalEdit, MechanicalTarget};
use boardstudio_core_engine::model::{
    Board, EditCommand, EditOperation, EditPhase, HardwareConfiguration, HardwareTopology,
    HardwareTransport, MechanicalConfiguration, MechanicalConstructionOwnership,
    MechanicalFeatureKind, Mount, MountKind, Operation, OutlineFeature, Part, PartDefinition,
    PhysicalBoardInstance, Pose2, ProjectDoc, Side, Vec2,
};
use boardstudio_core_engine::{CommittedScene, CoreEngine};
use boardstudio_core_mechanical::test_support::board_target;
use serde_json::json;

/// The generated closure-clearance part prefix of `mechanical::clearance`.
const PART_PREFIX: &str = "case-closure/";

fn configuration() -> MechanicalConfiguration {
    serde_json::from_value(json!({
        "boardId": "board",
        "method": "printed",
        "architecture": {
            "kind": "rigid",
            "integratedPlateFrame": false,
            "bottomStyle": "shell",
            "middleFrame": false
        },
        "plateThickness": 1.5,
        "plateFoamThickness": 0.5,
        "pcbThickness": 1.6,
        "bottomFoamThickness": 0.4,
        "bottomThickness": 3.0,
        "plateToPcb": 3.5,
        "wallThickness": 2.0,
        "clearance": 0.3,
        "openingAllowance": 0.25,
        "mounts": [],
        "closureMounts": [],
        "profiles": []
    }))
    .unwrap()
}

/// The normalized bundled mounting-hole catalogue entry projection expects.
fn hole_template() -> PartDefinition {
    boardstudio_core_engine::generators::catalogue()
        .unwrap()
        .into_iter()
        .find(|entry| entry.id == "generator:ceoloide/mounting_hole_npth")
        .unwrap()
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

fn mount(id: &str, x: f64, y: f64) -> Mount {
    Mount {
        id: id.into(),
        at: Vec2 { x, y },
        kind: MountKind::Hole,
        hole_diameter: 2.2,
        boss_diameter: None,
        height: None,
    }
}

// ---- closure clearance ---------------------------------------------------------------------

fn clearance_configuration(clearance: f64, mounts: Vec<Mount>) -> MechanicalConfiguration {
    let mut configuration = serde_json::from_value::<MechanicalConfiguration>(json!({
        "boardId": "board", "method": "printed",
        "architecture": {
            "kind": "rigid",
            "integratedPlateFrame": false,
            "bottomStyle": "shell",
            "middleFrame": false
        },
        "plateThickness": 1.5, "plateFoamThickness": 0.5, "pcbThickness": 1.6,
        "bottomFoamThickness": 0.5, "bottomThickness": 2.0,
        "plateToPcb": 3.0, "wallThickness": 2.0, "clearance": clearance,
        "profiles": [], "mounts": [], "closureMounts": []
    }))
    .unwrap();
    configuration.clearance = clearance;
    configuration.closure_mounts = Some(
        mounts
            .into_iter()
            .map(|mount| {
                boardstudio_core_engine::model::ClosureMount::new(
                    boardstudio_core_engine::model::ClosureMountKind::Screw,
                    mount,
                )
            })
            .collect(),
    );
    configuration
}

fn document_with_reference(reference: &str, mount_count: usize) -> ProjectDoc {
    let mut document = ProjectDoc::empty("doc", "Doc");
    let mut host = board("board");
    host.outline_ids = vec!["board-outline".into()];
    host.part_ids = vec!["authored".into()];
    document.boards.push(host);
    document.outline.push(OutlineFeature::Rect {
        id: "board-outline".into(),
        center: Vec2 { x: 10.0, y: 10.0 },
        size: Vec2 { x: 30.0, y: 30.0 },
        radius: 0.0,
        rotation: None,
        anchor_part_id: None,
        operation: Operation::Add,
    });
    let definition = hole_template();
    document.definitions.push(definition.clone());
    document.parts.push(Part {
        anchor: None,
        id: "authored".into(),
        definition_id: definition.id,
        reference: reference.into(),
        pose: Pose2 {
            at: Vec2 { x: 0.0, y: 0.0 },
            rotation: 0.0,
        },
        side: Side::Front,
        outline: None,
        keycap: None,
        locked: None,
        properties: None,
        generator_parameters: None,
    });
    // Mounts sit inside the authored part's fallback PCB envelope so they
    // are transferable PCB closures, not Case-only outboard closures.
    let mounts = (0..mount_count)
        .map(|index| Mount {
            id: "mount".into(),
            at: Vec2 {
                x: index as f64,
                y: 0.0,
            },
            kind: MountKind::Hole,
            hole_diameter: 2.2,
            boss_diameter: None,
            height: None,
        })
        .collect();
    document.mechanical = Some(clearance_configuration(0.0, mounts));
    document
}

fn open_core_document(document: ProjectDoc) -> (CoreEngine, ProjectDoc) {
    let mut engine = CoreEngine::new();
    match engine.open(document) {
        Ok(committed) => (engine, committed.document),
        reply => panic!("core rejected accepted-document fixture: {reply:?}"),
    }
}

#[test]
fn unsafe_or_exhausted_mh_references_fail_before_any_core_edit() {
    for (reference, mount_count) in [
        ("MH9007199254740992", 1),
        ("MH18446744073709551616", 1),
        ("MH9007199254740990", 2),
    ] {
        let (core, accepted) = open_core_document(document_with_reference(reference, mount_count));
        let error =
            project_owned_closure_clearance(accepted.clone(), &hole_template()).unwrap_err();
        assert!(error.to_ascii_lowercase().contains("reference"), "{error}");
        assert_eq!(accepted.parts[0].reference, reference);
        match core.snapshot() {
            Ok(committed) => assert_eq!(committed.document, accepted),
            reply => panic!("core snapshot failed after rejected planner result: {reply:?}"),
        }
    }
}

#[test]
fn safe_mh_reference_and_output_count_boundaries_remain_allocatable() {
    let (core, accepted) = open_core_document(document_with_reference("MH9007199254740989", 2));
    let projected = project_owned_closure_clearance(accepted.clone(), &hole_template()).unwrap();
    let generated = projected
        .parts
        .iter()
        .filter(|part| part.id.starts_with(PART_PREFIX))
        .collect::<Vec<_>>();
    assert_eq!(generated.len(), 2);
    assert_eq!(generated[0].reference, "MH9007199254740990");
    assert_eq!(generated[1].reference, "MH9007199254740991");
    match core.snapshot() {
        Ok(committed) => assert_eq!(committed.document, accepted),
        reply => panic!("core snapshot failed after pure projection: {reply:?}"),
    }
}

// ---- mirror-pair link and undo ---------------------------------------------------------------

fn mirror_instance(id: &str, mounts: Vec<Mount>) -> PhysicalBoardInstance {
    let mut mechanical = configuration();
    mechanical.mounts = mounts;
    PhysicalBoardInstance {
        id: id.into(),
        name: id.into(),
        board_id: "board".into(),
        half: id.into(),
        role: "controller".into(),
        flipped: false,
        controller_part_id: None,
        mechanical: Some(mechanical),
        construction_ownership: MechanicalConstructionOwnership::Local,
        mechanical_disabled: false,
        mechanical_identity_reservation: None,
    }
}

/// Two physical halves on one board, each with its own local mount geometry.
fn mirror_document() -> ProjectDoc {
    let mut doc = ProjectDoc::empty("doc", "Fixture");
    doc.boards.push(board("board"));
    doc.mechanical = Some(configuration());
    doc.hardware = Some(HardwareConfiguration {
        topology: HardwareTopology::Unibody,
        transport: HardwareTransport::None,
        instances: vec![
            mirror_instance("left", vec![mount("mount-1", 2.0, 3.0)]),
            mirror_instance("right", vec![mount("mount-1", 7.0, 3.0)]),
        ],
        boards: vec![],
        pairs: vec![],
    });
    doc
}

fn correspondence() -> MechanicalFeatureCorrespondence {
    MechanicalFeatureCorrespondence {
        kind: MechanicalFeatureKind::Mount,
        first_feature_id: "mount-1".into(),
        second_feature_id: "mount-1".into(),
        source_instance_id: None,
    }
}

fn link_edit(target: MechanicalTarget, pair_id: &str, source: &str) -> MechanicalEdit {
    MechanicalEdit {
        target,
        change: MechanicalChange::Pair(PairChange::Link {
            pair_id: pair_id.into(),
            members: ["left".into(), "right".into()],
            mapping: Pose2 {
                at: Vec2 { x: 0.0, y: 0.0 },
                rotation: 0.0,
            },
            construction_source: source.into(),
            correspondences: vec![correspondence()],
        }),
        mounting_hole: Some(Box::new(hole_template())),
    }
}

#[test]
fn an_end_to_end_link_commits_and_one_undo_restores_the_document() {
    let mut engine = CoreEngine::new();
    let before = mirror_document();
    let Ok(CommittedScene { document, .. }) = engine.open(before.clone()) else {
        panic!("open must succeed");
    };
    let revision = document.revision;
    let Ok(CommittedScene { document, .. }) = engine.commit_edit(EditCommand {
        base_revision: revision,
        transaction_id: "link".into(),
        phase: EditPhase::Commit,
        target_ids: vec![],
        operation: EditOperation::ApplyMechanicalEdit {
            edit: Box::new(link_edit(board_target(), "pair-left-right", "left")),
        },
    }) else {
        panic!("the link must commit");
    };
    assert_eq!(document.hardware.as_ref().unwrap().pairs.len(), 1);
    let Ok(CommittedScene { document, .. }) = engine.undo() else {
        panic!("undo must succeed");
    };
    assert_eq!(document.hardware, before.hardware);
    assert_eq!(document.mechanical, before.mechanical);
}

// ---- magnetic closures: placement, pair lifecycle and single-Undo batches ----------------------

use boardstudio_core_engine::model::{
    CaseClosureSpec, ClosureMount, ClosureMountKind, EnclosureArchitecture, GasketPlacement,
    MagneticRailAnchor, MechanicalFeatureState, MechanicalFeatureValue, MechanicalMirrorPair,
};

const RAIL: &str = "board:rail:0";

fn with_closure(configuration: &mut MechanicalConfiguration, spec: CaseClosureSpec) {
    let mut architecture = EnclosureArchitecture::plate_tab_gasket_default();
    if let EnclosureArchitecture::Gasket { closure, .. } = &mut architecture {
        *closure = spec;
    }
    configuration.architecture = architecture;
}

fn rail(id: &str, anchor: f64) -> MagneticRailAnchor {
    MagneticRailAnchor {
        id: id.into(),
        region_id: "board".into(),
        outline_key: "outline-key".into(),
        anchor,
        length: Some(20.0),
        placement: None,
        unlinked: false,
        suppressed: false,
    }
}

fn place_rails(target: MechanicalTarget, rails: Vec<MagneticRailAnchor>) -> MechanicalEdit {
    plain_edit(
        target,
        MechanicalChange::MagneticRail(MagneticRailChange::SetPlacement { rails }),
    )
}

fn plain_edit(target: MechanicalTarget, change: MechanicalChange) -> MechanicalEdit {
    MechanicalEdit {
        target,
        change,
        mounting_hole: Some(Box::new(hole_template())),
    }
}

fn instance_target(instance_id: &str) -> MechanicalTarget {
    MechanicalTarget::Instance {
        instance_id: instance_id.into(),
    }
}

/// Commits one Apply batch as a single revision, or returns the engine's rejection.
fn commit_batch(
    engine: &mut CoreEngine,
    transaction_id: &str,
    edits: Vec<MechanicalEdit>,
) -> Result<ProjectDoc, String> {
    let revision = match engine.snapshot() {
        Ok(committed) => committed.document.revision,
        reply => panic!("snapshot failed: {reply:?}"),
    };
    match engine.commit_edit(EditCommand {
        base_revision: revision,
        transaction_id: transaction_id.into(),
        phase: EditPhase::Commit,
        target_ids: vec![],
        operation: EditOperation::ApplyMechanicalEdits { edits },
    }) {
        Ok(CommittedScene { document, .. }) => Ok(document),
        reply => Err(format!("{reply:?}")),
    }
}

fn undo(engine: &mut CoreEngine) -> ProjectDoc {
    match engine.undo() {
        Ok(CommittedScene { document, .. }) => document,
        reply => panic!("undo must succeed: {reply:?}"),
    }
}

fn effective(doc: &ProjectDoc, target: &MechanicalTarget) -> MechanicalConfiguration {
    boardstudio_core_engine::mechanical::effective_inputs(doc, &[], target)
        .unwrap()
        .configuration
}

fn visible_rail(doc: &ProjectDoc, instance_id: &str) -> Option<MagneticRailAnchor> {
    effective(doc, &instance_target(instance_id))
        .magnetic_rails
        .into_iter()
        .flatten()
        .find(|rail| rail.id == RAIL)
}

fn pair(doc: &ProjectDoc) -> &MechanicalMirrorPair {
    &doc.hardware.as_ref().unwrap().pairs[0]
}

fn member_state(doc: &ProjectDoc, feature_id: &str, instance_id: &str) -> MechanicalFeatureState {
    pair(doc)
        .features
        .iter()
        .find(|feature| feature.id == feature_id)
        .and_then(|feature| {
            feature
                .members
                .iter()
                .find(|member| member.instance_id == instance_id)
        })
        .map(|member| member.state)
        .unwrap_or_else(|| panic!("{feature_id} has no {instance_id} member"))
}

/// Two linked physical halves whose shared gasket construction uses `spec`.
fn linked_magnetic_pair(spec: CaseClosureSpec, closure_mounts: Vec<ClosureMount>) -> CoreEngine {
    let mut before = mirror_document();
    for instance in &mut before.hardware.as_mut().unwrap().instances {
        let mechanical = instance.mechanical.as_mut().unwrap();
        with_closure(mechanical, spec.clone());
        // Each half carries its own copy of every corresponding closure site.
        mechanical.closure_mounts = Some(closure_mounts.clone());
    }
    let mut engine = CoreEngine::new();
    assert!(engine.open(before).is_ok(), "open must succeed");
    let mut link = link_edit(board_target(), "pair-left-right", "left");
    if let MechanicalChange::Pair(PairChange::Link {
        correspondences, ..
    }) = &mut link.change
    {
        correspondences.extend(closure_mounts.iter().map(|mount| {
            MechanicalFeatureCorrespondence {
                kind: MechanicalFeatureKind::ClosureMount,
                first_feature_id: mount.mount.id.clone(),
                second_feature_id: mount.mount.id.clone(),
                source_instance_id: None,
            }
        }));
    }
    commit_batch(&mut engine, "link", vec![link]).expect("the link must commit");
    engine
}

#[test]
fn single_board_magnetic_rail_placement_and_reset_commit_and_undo_as_one_step() {
    let mut before = ProjectDoc::empty("doc", "Fixture");
    before.boards.push(board("board"));
    let mut mechanical = configuration();
    with_closure(&mut mechanical, CaseClosureSpec::default_magnetic_rails());
    before.mechanical = Some(mechanical);
    let mut engine = CoreEngine::new();
    let Ok(CommittedScene {
        document: opened, ..
    }) = engine.open(before)
    else {
        panic!("open must succeed");
    };

    // Two placements in one batch land as one revision.
    let placed = commit_batch(
        &mut engine,
        "place",
        vec![
            place_rails(board_target(), vec![rail("board:rail:0", 0.25)]),
            place_rails(board_target(), vec![rail("board:rail:1", 0.6)]),
        ],
    )
    .unwrap();
    assert_eq!(placed.revision, opened.revision + 1);
    let rails = placed
        .mechanical
        .as_ref()
        .unwrap()
        .magnetic_rails
        .clone()
        .unwrap();
    assert_eq!(rails.len(), 2);
    assert!(
        rails
            .iter()
            .all(|rail| rail.placement == Some(GasketPlacement::User))
    );

    // A batch whose later edit is invalid commits nothing.
    let rejected = commit_batch(
        &mut engine,
        "partial",
        vec![
            place_rails(board_target(), vec![rail("board:rail:2", 0.1)]),
            place_rails(board_target(), vec![rail("board:rail:3", 7.0)]),
        ],
    );
    assert!(rejected.is_err());
    match engine.snapshot() {
        Ok(committed) => assert_eq!(committed.document.mechanical, placed.mechanical),
        reply => panic!("snapshot failed: {reply:?}"),
    }

    let reset = commit_batch(
        &mut engine,
        "reset",
        vec![plain_edit(
            board_target(),
            MechanicalChange::MagneticRail(MagneticRailChange::Reset),
        )],
    )
    .unwrap();
    assert_eq!(reset.mechanical.as_ref().unwrap().magnetic_rails, None);
    assert_eq!(undo(&mut engine).mechanical, placed.mechanical);
    assert_eq!(undo(&mut engine).mechanical, opened.mechanical);
}

#[test]
fn mirrored_magnetic_rails_link_localize_omit_and_rejoin_with_atomic_undo() {
    let mut engine = linked_magnetic_pair(CaseClosureSpec::default_magnetic_rails(), vec![]);

    // Placing a rail on one half links it; the partner shows the same perimeter anchor.
    let linked = commit_batch(
        &mut engine,
        "place",
        vec![place_rails(instance_target("left"), vec![rail(RAIL, 0.25)])],
    )
    .unwrap();
    assert_eq!(
        member_state(&linked, RAIL, "right"),
        MechanicalFeatureState::Linked
    );
    for half in ["left", "right"] {
        let shown = visible_rail(&linked, half).expect("both halves show the rail");
        assert_eq!((shown.anchor, shown.length), (0.25, Some(20.0)), "{half}");
    }

    // Moving the linked rail reflects to the partner in the same revision.
    let moved = commit_batch(
        &mut engine,
        "move",
        vec![place_rails(instance_target("left"), vec![rail(RAIL, 0.4)])],
    )
    .unwrap();
    assert_eq!(visible_rail(&moved, "right").unwrap().anchor, 0.4);

    // Make local and drift the local copy in one batch; one Undo restores the link.
    let localized = commit_batch(
        &mut engine,
        "localize",
        vec![
            plain_edit(
                instance_target("left"),
                MechanicalChange::Pair(PairChange::MakeFeatureLocal {
                    feature_id: RAIL.into(),
                    instance_id: "right".into(),
                }),
            ),
            place_rails(instance_target("right"), vec![rail(RAIL, 0.7)]),
        ],
    )
    .unwrap();
    assert_eq!(
        member_state(&localized, RAIL, "right"),
        MechanicalFeatureState::Local
    );
    assert_eq!(visible_rail(&localized, "right").unwrap().anchor, 0.7);
    assert_eq!(visible_rail(&localized, "left").unwrap().anchor, 0.4);
    assert_eq!(undo(&mut engine).hardware, moved.hardware);

    // Omit hides the rail on one half only; rejoin restores the linked value.
    let omitted = commit_batch(
        &mut engine,
        "omit",
        vec![plain_edit(
            instance_target("left"),
            MechanicalChange::Pair(PairChange::OmitFeatureMember {
                feature_id: RAIL.into(),
                instance_id: "right".into(),
            }),
        )],
    )
    .unwrap();
    assert!(visible_rail(&omitted, "right").is_none());
    assert_eq!(visible_rail(&omitted, "left").unwrap().anchor, 0.4);
    let rejoined = commit_batch(
        &mut engine,
        "rejoin",
        vec![plain_edit(
            instance_target("left"),
            MechanicalChange::Pair(PairChange::RejoinFeatureMember {
                feature_id: RAIL.into(),
                instance_id: "right".into(),
                source_instance_id: "left".into(),
            }),
        )],
    )
    .unwrap();
    assert_eq!(
        member_state(&rejoined, RAIL, "right"),
        MechanicalFeatureState::Linked
    );
    assert_eq!(visible_rail(&rejoined, "right").unwrap().anchor, 0.4);
    assert_eq!(undo(&mut engine).hardware, omitted.hardware);
    assert_eq!(undo(&mut engine).hardware, moved.hardware);
}

#[test]
fn mirrored_discrete_magnet_sites_move_together_and_undo_as_one_step() {
    let magnets = CaseClosureSpec::Magnets {
        diameter_mm: 3.0,
        depth_mm: 2.1,
        step_height_mm: 3.0,
        radial_clearance_mm: 0.2,
        min_per_half: 2,
    };
    let mut engine = linked_magnetic_pair(
        magnets,
        vec![ClosureMount::new(
            ClosureMountKind::Magnet,
            mount("magnet-1", 4.0, 5.0),
        )],
    );
    let linked = match engine.snapshot() {
        Ok(committed) => committed.document,
        reply => panic!("snapshot failed: {reply:?}"),
    };
    let site = |doc: &ProjectDoc, half: &str| {
        effective(doc, &instance_target(half))
            .closure_mounts
            .into_iter()
            .flatten()
            .find(|mount| mount.mount.id == "magnet-1")
            .map(|mount| mount.mount.at)
    };
    assert_eq!(
        member_state(&linked, "magnet-1", "right"),
        MechanicalFeatureState::Linked
    );
    assert_eq!(site(&linked, "right"), Some(Vec2 { x: -4.0, y: 5.0 }));

    // A placement Apply moves the linked magnet site; the partner follows in the same revision.
    let moved = commit_batch(
        &mut engine,
        "move-magnet",
        vec![plain_edit(
            instance_target("left"),
            MechanicalChange::Mount(MountChange::SetClosureMounts(vec![ClosureMount::new(
                ClosureMountKind::Magnet,
                mount("magnet-1", 6.0, 5.0),
            )])),
        )],
    )
    .unwrap();
    assert_eq!(moved.revision, linked.revision + 1);
    assert_eq!(site(&moved, "left"), Some(Vec2 { x: 6.0, y: 5.0 }));
    assert_eq!(site(&moved, "right"), Some(Vec2 { x: -6.0, y: 5.0 }));
    let MechanicalFeatureValue::ClosureMount { closure: stored } = &pair(&moved)
        .features
        .iter()
        .find(|feature| feature.id == "magnet-1")
        .unwrap()
        .value
    else {
        panic!("a magnet site stores its typed closure mount");
    };
    assert_eq!(stored.mount.at, Vec2 { x: 6.0, y: 5.0 });

    // Rails are unavailable under a discrete magnet closure, and the batch stays atomic.
    assert!(
        commit_batch(
            &mut engine,
            "rails-under-magnets",
            vec![
                plain_edit(
                    instance_target("left"),
                    MechanicalChange::Mount(MountChange::SetClosureMounts(vec![
                        ClosureMount::new(ClosureMountKind::Magnet, mount("magnet-1", 8.0, 5.0)),
                    ])),
                ),
                place_rails(instance_target("left"), vec![rail(RAIL, 0.2)]),
            ],
        )
        .is_err()
    );
    assert_eq!(undo(&mut engine).hardware, linked.hardware);
}

#[test]
fn remove_magnetic_rail_placement_and_pin_updates_commit_and_undo_through_engine() {
    let mut engine = linked_magnetic_pair(CaseClosureSpec::default_magnetic_rails(), vec![]);
    let first = commit_batch(
        &mut engine,
        "place-two",
        vec![place_rails(
            instance_target("left"),
            vec![rail("rail-a", 0.2), rail("rail-b", 0.7)],
        )],
    )
    .unwrap();
    assert_eq!(
        effective(&first, &instance_target("right"))
            .magnetic_rails
            .unwrap()
            .len(),
        2
    );
    let removed_one = commit_batch(
        &mut engine,
        "remove-one",
        vec![plain_edit(
            instance_target("left"),
            MechanicalChange::MagneticRail(MagneticRailChange::Remove {
                rail_id: "rail-a".into(),
            }),
        )],
    )
    .unwrap();
    let right_rails = effective(&removed_one, &instance_target("right"))
        .magnetic_rails
        .unwrap();
    assert_eq!(right_rails.len(), 1);
    assert_eq!(right_rails[0].id, "rail-b");
    assert_eq!(undo(&mut engine).hardware, first.hardware);
}
