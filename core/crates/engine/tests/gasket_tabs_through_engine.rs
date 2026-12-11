//! Slice 2 through the engine: Decision 2 promotion (move / rotate /
//! generator-parameter edits take ownership of auto-placed gasket tabs),
//! Decision 1 removal through commits (one Undo step restores), and the tab
//! mirror-exception lifecycle (omit / local / source delete / linked refusal).

use boardstudio_core_engine::mechanical::change::{
    MechanicalChange, MechanicalEdit, MechanicalTarget,
};
use boardstudio_core_engine::mechanical::gasket::shared::is_auto_placed_gasket_tab;
use boardstudio_core_engine::model::{
    EditCommand, EditOperation, EditPhase, EnclosureArchitecture, HalfExceptionState,
    MirroredItemKind, Part, Position, ProjectDoc, Vec2,
};
use boardstudio_core_engine::{CommittedScene as Scene, CoreEngine};
use boardstudio_core_mirrored_half::{MirrorOverride, project_document};
use boardstudio_model::mirrored_half::{derived_part, mirrored_part_id};
use serde_json::json;

fn document() -> ProjectDoc {
    let mut value = serde_json::to_value(ProjectDoc::empty("tabs", "Tabs")).unwrap();
    value["boards"] = json!([
        {"id":"board","name":"Board","partIds":["a"],"outlineIds":["left","right"],
         "netIds":[],"thickness":1.6,"traces":[],"vias":[]}
    ]);
    value["layouts"] = json!([
        {"id":"left","name":"Left","boardId":"board","matrixIds":["m"],"partIds":["a"]},
        {"id":"right","name":"Right","boardId":"board","matrixIds":[],"partIds":[]}
    ]);
    value["matrices"] = json!([{
        "id":"m","rows":1,"columns":1,"pitch":{"x":19.0,"y":19.0},
        "origin":{"x":30.0,"y":20.0},"rotation":0.0,"definitionId":"switch",
        "partIds":[],"boardId":"board","cells":[]
    }]);
    value["definitions"] = json!([
        {"id":"switch","name":"Switch","kind":"switch","courtyard":[],"pads":[]}
    ]);
    value["parts"] = json!([
        {"id":"a","definitionId":"switch","reference":"SW1",
         "pose":{"at":{"x":30.0,"y":20.0},"rotation":0.0},"side":"front"}
    ]);
    value["outline"] = json!([
        {"kind":"polygon","id":"left","operation":"add","points":[
            {"x":0.0,"y":0.0},{"x":60.0,"y":0.0},{"x":60.0,"y":40.0},{"x":0.0,"y":40.0}]},
        {"kind":"polygon","id":"right","operation":"add","points":[
            {"x":70.0,"y":0.0},{"x":130.0,"y":0.0},{"x":130.0,"y":40.0},{"x":70.0,"y":40.0}]}
    ]);
    value["mirroredPairs"] = json!([{
        "id":"right",
        "source":{"kind":"sameBoardLayout","id":"left"},
        "destination":{"kind":"sameBoardLayout","id":"right"},
        "mapping":{"at":{"x":130.0,"y":0.0},"rotation":0.0},
        "overrides":[]
    }]);
    value["mechanical"] = json!({
        "boardId":"board","method":"printed","mount":"tray","plateThickness":1.5,
        "plateFoamThickness":1.0,"pcbThickness":1.6,"bottomFoamThickness":0.5,
        "batteryHeight":0.0,"bottomThickness":2.0,"plateToPcb":3.5,
        "wallThickness":2.0,"clearance":0.2,"profiles":[]
    });
    serde_json::from_value(value).unwrap()
}

fn commit(
    engine: &mut CoreEngine,
    transaction_id: &str,
    operation: EditOperation,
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
        operation,
    }) {
        Ok(Scene { document, .. }) => Ok(document),
        Err(message) => Err(message),
    }
}

fn architecture_edit(carrier: &str) -> MechanicalEdit {
    let architecture = match carrier {
        "pcb" => EnclosureArchitecture::floating_pcb_gasket_default(),
        _ => EnclosureArchitecture::plate_tab_gasket_default(),
    };
    MechanicalEdit {
        target: MechanicalTarget::Board {
            board_id: "board".into(),
        },
        change: MechanicalChange::SetArchitecture(Some(architecture)),
        mounting_hole: None,
    }
}

fn commit_architecture(engine: &mut CoreEngine, id: &str, carrier: &str) -> ProjectDoc {
    commit(
        engine,
        id,
        EditOperation::ApplyMechanicalEdit {
            edit: Box::new(architecture_edit(carrier)),
        },
    )
    .unwrap_or_else(|message| panic!("{carrier} architecture must commit: {message}"))
}

fn auto_tabs(document: &ProjectDoc) -> Vec<&Part> {
    document
        .parts
        .iter()
        .filter(|part| is_auto_placed_gasket_tab(part))
        .collect()
}

fn tab_parts(document: &ProjectDoc) -> Vec<&Part> {
    document
        .parts
        .iter()
        .filter(|part| part.id.starts_with("gasket-tab/"))
        .collect()
}

fn derived_id(document: &ProjectDoc, source_id: &str) -> String {
    let pair = &document.mirrored_pairs[0];
    mirrored_part_id(document, pair, source_id)
}

#[test]
fn manual_edits_promote_auto_tabs_and_promoted_tabs_survive_leaving_pcb() {
    let mut engine = CoreEngine::new();
    let accepted = match engine.open(document()) {
        Ok(Scene { document, .. }) => document,
        reply => panic!("open must succeed: {reply:?}"),
    };
    assert!(tab_parts(&accepted).is_empty());

    // Entering PCB gasket auto-places four source tabs.
    let placed = commit_architecture(&mut engine, "pcb", "pcb");
    let tabs = tab_parts(&placed);
    assert_eq!(tabs.len(), 4);
    assert_eq!(auto_tabs(&placed).len(), 4);
    for tab in &tabs {
        assert!(
            tab.anchor.as_ref().is_some_and(|anchor| anchor.is_edge()),
            "{} is edge-anchored",
            tab.id
        );
    }
    let moved_id = tabs[0].id.clone();
    let rotated_id = tabs[1].id.clone();
    let param_id = tabs[2].id.clone();
    let untouched_id = tabs[3].id.clone();

    // A manual move re-anchors the tab and promotes it.
    let before = tabs[0].pose.at;
    let moved = commit(
        &mut engine,
        "move",
        EditOperation::MoveParts {
            positions: vec![Position {
                id: moved_id.clone(),
                at: Vec2 {
                    x: before.x + 5.0,
                    y: before.y,
                },
            }],
        },
    )
    .expect("manual move commits");
    let moved_tab = moved.parts.iter().find(|part| part.id == moved_id).unwrap();
    assert!(
        !is_auto_placed_gasket_tab(moved_tab),
        "a manual move promotes the tab"
    );
    assert!(
        moved_tab
            .anchor
            .as_ref()
            .is_some_and(|anchor| anchor.is_edge()),
        "a manual move re-anchors instead of detaching"
    );

    // An explicit rotation detaches the edge anchor and promotes the tab.
    let rotated = commit(
        &mut engine,
        "rotate",
        EditOperation::SetPartRotation {
            part_id: rotated_id.clone(),
            rotation: 45.0,
        },
    )
    .expect("manual rotation commits");
    let rotated_tab = rotated
        .parts
        .iter()
        .find(|part| part.id == rotated_id)
        .unwrap();
    assert!(
        !is_auto_placed_gasket_tab(rotated_tab),
        "a manual rotation promotes the tab"
    );
    assert!(
        rotated_tab.anchor.is_none(),
        "an explicit rotation detaches the edge-derived orientation"
    );
    assert!((rotated_tab.pose.rotation - 45.0).abs() < 1e-9);

    // A generator-parameter edit (whole-document replacement) promotes too.
    let mut replaced = rotated.clone();
    replaced
        .parts
        .iter_mut()
        .find(|part| part.id == param_id)
        .unwrap()
        .generator_parameters = Some([("width".to_string(), json!(12.0))].into_iter().collect());
    let edited = commit(
        &mut engine,
        "params",
        EditOperation::ReplaceDocument {
            document: Box::new(replaced),
        },
    )
    .expect("parameter edit commits");
    let param_tab = edited
        .parts
        .iter()
        .find(|part| part.id == param_id)
        .unwrap();
    assert!(
        !is_auto_placed_gasket_tab(param_tab),
        "a generator-parameter edit promotes the tab"
    );
    assert_eq!(auto_tabs(&edited).len(), 1);

    // Leaving PCB gasket removes only the untouched auto tab; one Undo step
    // restores it.
    let removed = commit_architecture(&mut engine, "plate", "plate");
    let survivors = tab_parts(&removed);
    assert_eq!(survivors.len(), 3);
    assert!(survivors.iter().any(|tab| tab.id == moved_id));
    assert!(survivors.iter().any(|tab| tab.id == rotated_id));
    assert!(survivors.iter().any(|tab| tab.id == param_id));
    assert!(
        survivors.iter().all(|tab| !is_auto_placed_gasket_tab(tab)),
        "only promoted tabs survive"
    );
    let restored = match engine.undo() {
        Ok(Scene { document, .. }) => document,
        reply => panic!("undo must succeed: {reply:?}"),
    };
    assert_eq!(tab_parts(&restored).len(), 4);
    let revived = restored
        .parts
        .iter()
        .find(|part| part.id == untouched_id)
        .unwrap();
    assert!(is_auto_placed_gasket_tab(revived));
}

#[test]
fn detach_promotes_and_local_copies_take_manual_edits() {
    let mut engine = CoreEngine::new();
    let _ = match engine.open(document()) {
        Ok(Scene { document, .. }) => document,
        reply => panic!("open must succeed: {reply:?}"),
    };
    let placed = commit_architecture(&mut engine, "pcb", "pcb");
    let tabs = tab_parts(&placed);
    assert_eq!(tabs.len(), 4);

    // Detaching the anchor promotes the tab.
    let detached = commit(
        &mut engine,
        "detach",
        EditOperation::DetachPartAnchor {
            part_id: tabs[0].id.clone(),
        },
    )
    .expect("detach commits");
    let tab = detached
        .parts
        .iter()
        .find(|part| part.id == tabs[0].id)
        .unwrap();
    assert!(tab.anchor.is_none());
    assert!(!is_auto_placed_gasket_tab(tab));

    // A Local copy of an auto tab takes manual edits (and promotes its copy).
    let source_id = tabs[1].id.clone();
    let target_id = derived_id(&detached, &source_id);
    let local = commit(
        &mut engine,
        "local",
        EditOperation::SetHalfException {
            pair_id: "right".into(),
            kind: MirroredItemKind::Part,
            mirror_id: target_id.clone(),
            state: HalfExceptionState::Local,
        },
    )
    .expect("making the copy local commits");
    let local_id = local.mirrored_pairs[0]
        .overrides
        .iter()
        .find_map(|item| match &item.state {
            MirrorOverride::Local(part) => Some(part.id.clone()),
            _ => None,
        })
        .expect("local override payload");
    let edited = commit(
        &mut engine,
        "move-local",
        EditOperation::MoveParts {
            positions: vec![Position {
                id: local_id.clone(),
                at: Vec2 { x: 90.0, y: 20.0 },
            }],
        },
    )
    .expect("local move commits");
    let payload = edited.mirrored_pairs[0]
        .overrides
        .iter()
        .find_map(|item| match &item.state {
            MirrorOverride::Local(part) => Some(part),
            _ => None,
        })
        .unwrap();
    assert_eq!(payload.pose.at, Vec2 { x: 90.0, y: 20.0 });
    assert!(
        payload.anchor.is_none(),
        "moving a local copy detaches its edge anchor so the drop sticks"
    );
    assert!(
        !is_auto_placed_gasket_tab(payload),
        "editing a local copy promotes it"
    );

    // Deleting the local copy omits it (the source stands).
    let unlinked = commit(
        &mut engine,
        "delete-local",
        EditOperation::RemoveParts {
            ids: vec![local_id.clone()],
        },
    )
    .expect("local delete commits");
    assert!(
        matches!(
            unlinked.mirrored_pairs[0].overrides.as_slice(),
            [item] if item.source_id == source_id
                && matches!(item.state, MirrorOverride::Omitted)
        ),
        "deleting a local copy omits its source"
    );
    assert!(
        unlinked.parts.iter().any(|part| part.id == source_id),
        "the source stands"
    );
}

#[test]
fn omit_source_delete_and_linked_refusal_cover_the_tab_lifecycle() {
    let mut engine = CoreEngine::new();
    let _ = match engine.open(document()) {
        Ok(Scene { document, .. }) => document,
        reply => panic!("open must succeed: {reply:?}"),
    };
    let placed = commit_architecture(&mut engine, "pcb", "pcb");
    let tabs = tab_parts(&placed);
    assert_eq!(tabs.len(), 4);
    let source_id = tabs[0].id.clone();
    let target_id = derived_id(&placed, &source_id);
    assert!(derived_part(&placed, &target_id).is_some());

    // Omitting the derived copy drops it from the projection.
    let omitted = commit(
        &mut engine,
        "omit",
        EditOperation::SetHalfException {
            pair_id: "right".into(),
            kind: MirroredItemKind::Part,
            mirror_id: target_id.clone(),
            state: HalfExceptionState::Omitted,
        },
    )
    .expect("omitting the derived copy commits");
    assert_eq!(omitted.mirrored_pairs[0].overrides.len(), 1);
    let projected = project_document(&omitted);
    assert!(
        projected
            .geometry()
            .parts
            .iter()
            .all(|part| part.id != target_id),
        "omitted copy leaves the projection"
    );
    // The linked source still stands while omitted.
    assert!(omitted.parts.iter().any(|part| part.id == source_id));

    // Deleting the source removes the derived copy and prunes its override.
    let deleted = commit(
        &mut engine,
        "delete-source",
        EditOperation::RemoveParts {
            ids: vec![source_id.clone()],
        },
    )
    .expect("source delete commits");
    assert!(
        deleted.parts.iter().all(|part| part.id != source_id),
        "source is gone"
    );
    assert!(
        deleted.mirrored_pairs[0].overrides.is_empty(),
        "RemoveParts prunes overrides keyed by removed sources"
    );
    let projected = project_document(&deleted);
    assert!(
        projected
            .geometry()
            .parts
            .iter()
            .all(|part| !part.id.contains(&source_id)),
        "neither source nor derived survive"
    );

    // A linked derived copy still refuses direct deletion.
    let survivor_id = tabs[1].id.clone();
    let survivor_target = derived_id(&deleted, &survivor_id);
    let refusal = commit(
        &mut engine,
        "linked-delete",
        EditOperation::RemoveParts {
            ids: vec![survivor_target],
        },
    )
    .unwrap_err();
    assert!(
        refusal.contains("is linked"),
        "unexpected refusal: {refusal}"
    );
}

#[test]
fn split_gap_changes_move_derived_tabs_with_the_mapping() {
    let mut engine = CoreEngine::new();
    let _ = match engine.open(document()) {
        Ok(Scene { document, .. }) => document,
        reply => panic!("open must succeed: {reply:?}"),
    };
    let placed = commit_architecture(&mut engine, "pcb", "pcb");
    let before = project_document(&placed);
    let source_id = tab_parts(&placed)[0].id.clone();
    let target_id = derived_id(&placed, &source_id);
    let derived_before = before
        .geometry()
        .parts
        .iter()
        .find(|part| part.id == target_id)
        .unwrap()
        .pose
        .at;
    let source_before = placed
        .parts
        .iter()
        .find(|part| part.id == source_id)
        .unwrap()
        .pose
        .at;

    // Widening the split gap re-maps the destination half.
    let mut widened = placed.clone();
    widened.mirrored_pairs[0].mapping.at.x = 150.0;
    let moved = commit(
        &mut engine,
        "gap",
        EditOperation::ReplaceDocument {
            document: Box::new(widened),
        },
    )
    .expect("gap change commits");
    let after = project_document(&moved);
    let derived_after = after
        .geometry()
        .parts
        .iter()
        .find(|part| part.id == target_id)
        .unwrap()
        .pose
        .at;
    let source_after = moved
        .parts
        .iter()
        .find(|part| part.id == source_id)
        .unwrap()
        .pose
        .at;
    assert!((derived_after.x - derived_before.x - 20.0).abs() < 1e-9);
    assert!((derived_after.y - derived_before.y).abs() < 1e-9);
    assert_eq!(source_after, source_before, "the source half stands still");
}
