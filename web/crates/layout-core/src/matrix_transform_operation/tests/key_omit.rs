//! Ticket 34: per-key Omit/Rejoin resolves to the typed half-exception intents with
//! atomicity and Undo. Native: no browser needed.

use super::super::{
    KeyHalfException, key_half_exception, key_half_exception_at_resolver,
    key_half_exception_resolver,
};
use boardstudio_application::{AcceptedSnapshot, Resolution, SessionEpoch, SnapshotToken};
use boardstudio_model::model::{EditOperation, HalfExceptionState, ProjectDoc, SceneDelta};
use std::sync::Arc;

/// Derived ids through pair `pair`: independent parts fold the pair id in,
/// matrix members derive under the hex-prefixed matrix id.
const MIRROR_KEY: &str = "4/pair/part/source-key";
const MIRROR_MEMBER: &str = "matrix/mirror_70616972_s-m/r0c0";
pub(super) const DERIVED_MATRIX: &str = "mirror_70616972_s-m";

pub(super) fn pair_doc() -> ProjectDoc {
    let mut document: ProjectDoc = serde_json::from_value(serde_json::json!({
        "id": "omit", "name": "Omit", "format": "boardstudio/v2", "revision": 0,
        "parameters": {},
        "formatVersion": boardstudio_model::document_format::CURRENT_VERSION,
        "boards": [
            {"id": "source-board", "name": "Source",
             "partIds": ["source-key", "matrix/s-m/r0c0"],
             "outlineIds": [], "netIds": [], "thickness": 1.6},
            {"id": "mirror-board", "name": "Mirror", "partIds": [],
             "outlineIds": [], "netIds": [], "thickness": 1.6}
        ],
        "parts": [
            {"id": "source-key", "definitionId": "sw", "reference": "S1",
             "pose": {"at": {"x": 0.0, "y": 0.0}, "rotation": 0.0}, "side": "front"},
            {"id": "matrix/s-m/r0c0", "definitionId": "sw", "reference": "S2",
             "pose": {"at": {"x": 19.0, "y": 0.0}, "rotation": 0.0}, "side": "front"}
        ],
        "definitions": [{"id": "sw", "name": "SW", "kind": "switch",
            "courtyard": [], "pads": []}],
        "matrices": [{
            "id": "s-m", "rows": 1, "columns": 1, "pitch": {"x": 19.0, "y": 19.0},
            "origin": {"x": 0.0, "y": 0.0}, "definitionId": "sw", "boardId": "source-board",
            "partIds": ["matrix/s-m/r0c0"],
            "cells": [{"row": 0, "column": 0, "enabled": true, "assemblies": []}]
        }],
        "layouts": [], "nets": [], "outline": [],
        "boardOutlines": [], "materials": [], "assets": [],
        "constraints": []
    }))
    .unwrap();
    document.mirrored_pairs = serde_json::from_value(serde_json::json!([{
        "id": "pair",
        "source": {"kind": "secondBoard", "id": "source-board"},
        "destination": {"kind": "secondBoard", "id": "mirror-board"},
        "mapping": {"at": {"x": 200.0, "y": 0.0}, "rotation": 0.0},
        "overrides": []
    }]))
    .unwrap();
    document.hardware = serde_json::from_value(serde_json::json!({
        "topology": "split", "transport": "wired",
        "instances": [
            {"id": "s", "name": "Source", "boardId": "source-board",
             "half": "left", "role": "central", "flipped": false,
             "controllerPartId": null, "mechanical": null},
            {"id": "m", "name": "Mirror", "boardId": "mirror-board",
             "half": "right", "role": "central", "flipped": false,
             "controllerPartId": null, "mechanical": null}
        ],
        "pairs": [{
            "id": "pair", "members": ["s", "m"],
            "constructionSource": "s",
            "mapping": {"at": {"x": 200.0, "y": 0.0}, "rotation": 0.0},
            "construction": {
                "method": "printed", "architecture": {
                    "kind": "rigid", "integratedPlateFrame": false,
                    "bottomStyle": "shell", "middleFrame": false
                },
                "plateThickness": 1.5,
                "plateFoamThickness": 0.0, "bottomFoamThickness": 0.0,
                "bottomThickness": 2.0, "plateToPcb": 3.5,
                "wallThickness": 0.2, "clearance": 0.2
            },
            "halves": {
                "sourceBoardId": "source-board", "mirrorBoardId": "mirror-board"
            }
        }]
    }))
    .unwrap();
    document
}

/// `pair_doc` with an Omitted override on the source of the named derived
/// mirror member.
fn omitted(mut document: ProjectDoc, mirror_id: &str) -> ProjectDoc {
    let pair_index = document
        .mirrored_pairs
        .iter()
        .position(|pair| {
            boardstudio_model::mirrored_half::pair_derivation(&document, pair, mirror_id).is_some()
        })
        .expect("omitted fixture member derives through a pair");
    let source_id = {
        let pair = &document.mirrored_pairs[pair_index];
        boardstudio_model::mirrored_half::pair_derivation(&document, pair, mirror_id)
            .map(|(source, _)| source.to_owned())
            .unwrap()
    };
    document.mirrored_pairs[pair_index].overrides.push(
        serde_json::from_value(serde_json::json!(
            {"sourceId": source_id, "state": {"kind": "omitted"}}
        ))
        .unwrap(),
    );
    document
}

fn snapshot(document: ProjectDoc) -> AcceptedSnapshot {
    AcceptedSnapshot {
        token: SnapshotToken(1),
        session_epoch: SessionEpoch(1),
        document: Arc::new(document),
        scene: Arc::new(SceneDelta {
            module_scenes: vec![],
            revision: 0,
            transaction_id: "key-omit-test".into(),
            changed_ids: vec![],
            transforms: vec![],
            matrix_scenes: vec![],
            board_contours: vec![],
            board_readiness: vec![],
            board_outline_scenes: vec![],
            finding_markers: vec![],
            findings: vec![],
            readiness: boardstudio_model::model::Readiness {
                layout: false,
                outline: false,
                pcb: false,
                case_ready: false,
            },
        }),
    }
}

fn half_exception(mirror_id: &str, state: HalfExceptionState) -> EditOperation {
    EditOperation::SetHalfException {
        pair_id: "pair".into(),
        mirror_id: mirror_id.into(),
        state,
    }
}

fn resolve(accepted: &AcceptedSnapshot, pair: &str, mirror: &str, omit: bool) -> Resolution {
    key_half_exception_resolver(pair.into(), mirror.into(), omit).resolve(accepted)
}

fn submitted(resolution: Resolution) -> EditOperation {
    match resolution {
        Resolution::Submit(command) => command.operation,
        Resolution::Unchanged => panic!("the intent must submit"),
        Resolution::Retire(message) => panic!("the intent must not retire: {message}"),
    }
}

#[test]
fn omit_submits_part_omitted_and_rejoin_submits_linked() {
    let accepted = snapshot(pair_doc());
    assert_eq!(
        submitted(resolve(&accepted, "pair", MIRROR_KEY, true)),
        half_exception(MIRROR_KEY, HalfExceptionState::Omitted)
    );
    // Rejoining a linked key changes nothing.
    let rejoin = resolve(&accepted, "pair", MIRROR_KEY, false);
    assert!(matches!(rejoin, Resolution::Unchanged));
}

#[test]
fn rejoin_clears_an_omitted_overlay_and_unknown_members_retire() {
    let accepted = snapshot(omitted(pair_doc(), MIRROR_KEY));
    assert_eq!(
        submitted(resolve(&accepted, "pair", MIRROR_KEY, false)),
        half_exception(MIRROR_KEY, HalfExceptionState::Linked)
    );
    // The same state is Unchanged; an unknown member or pair retires.
    let omit = resolve(&accepted, "pair", MIRROR_KEY, true);
    assert!(matches!(omit, Resolution::Unchanged));
    for (pair, mirror) in [("pair", "ghost"), ("ghost", MIRROR_KEY)] {
        let resolution = resolve(&accepted, pair, mirror, true);
        assert!(
            matches!(resolution, Resolution::Retire(_)),
            "{pair}/{mirror}"
        );
    }
}

#[test]
fn projection_helper_reports_pair_and_omitted_state() {
    let accepted = snapshot(pair_doc());
    assert_eq!(
        key_half_exception(&accepted.document, MIRROR_KEY),
        Some(KeyHalfException {
            pair_id: "pair".into(),
            mirror_id: MIRROR_KEY.into(),
            omitted: false,
        })
    );
    assert_eq!(key_half_exception(&accepted.document, "source-key"), None);
    assert_eq!(key_half_exception(&accepted.document, "ghost"), None);
    let omitted = snapshot(omitted(pair_doc(), MIRROR_KEY));
    assert!(
        key_half_exception(&omitted.document, MIRROR_KEY)
            .is_some_and(|exception| exception.omitted),
        "the projection surfaces the Omitted overlay"
    );
}

#[test]
fn rejoin_resolves_an_omitted_key_without_a_scene_cell() {
    // Mirrored matrix members carry derived identities, so the Omitted override names the
    // canonical member the scene no longer shows.
    let accepted = snapshot(omitted(pair_doc(), MIRROR_MEMBER));
    // No scene cells exist, yet the Omitted override resolves the member.
    let rejoin =
        key_half_exception_at_resolver(DERIVED_MATRIX.into(), 0, 0, false).resolve(&accepted);
    let operation = submitted(rejoin);
    assert_eq!(
        operation,
        half_exception(MIRROR_MEMBER, HalfExceptionState::Linked)
    );
}

#[test]
fn companion_pose_override_keeps_omit_toggle_and_resolves() {
    let mut doc = pair_doc();
    doc.mirrored_pairs[0].overrides.push(
        serde_json::from_value(serde_json::json!({
            "sourceId": "source-key",
            "state": {
                "kind": "companionPose",
                "payload": { "at": { "x": 0.5, "y": -0.25 }, "rotation": 5.0 }
            }
        }))
        .unwrap(),
    );
    let accepted = snapshot(doc);
    assert_eq!(
        key_half_exception(&accepted.document, MIRROR_KEY),
        Some(KeyHalfException {
            pair_id: "pair".into(),
            mirror_id: MIRROR_KEY.into(),
            omitted: false,
        })
    );
    assert_eq!(
        submitted(resolve(&accepted, "pair", MIRROR_KEY, true)),
        half_exception(MIRROR_KEY, HalfExceptionState::Omitted)
    );
}
