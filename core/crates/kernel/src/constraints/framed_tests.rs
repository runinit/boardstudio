//! Framed relations resolved through the shared solver graph, against hand-computed oracles.
//!
//! Pair P maps the alpha instance to the beta instance with theta = 36.86989764584402 and
//! t = (20, -7), so its independent position map is
//! `F(x, y) = (20 - 0.8x - 0.6y, -7 - 0.6x + 0.8y)`.

use super::endpoints::ConstraintEndpoint;
use super::relation::ConstraintRelation;
use crate::model::{Constraint, Pose2, ProjectDoc, Vec2};
use serde_json::json;

const TOLERANCE: f64 = 1e-9;

fn part(id: &str, x: f64, y: f64, rotation: f64) -> serde_json::Value {
    json!({
        "id": id, "definitionId": "key", "reference": id, "side": "front",
        "pose": {"at": {"x": x, "y": y}, "rotation": rotation}
    })
}

/// Derived mirror ids through pair/A: `6/pair/A/part/<source>`.
const MIRROR_T: &str = "6/pair/A/part/alpha/T";
const MIRROR_S: &str = "6/pair/A/part/alpha/S";

/// alpha/T and alpha/S are authored; their mirrors derive through pair/A.
/// local/P and the free parts have no pair.
fn document(translation: (f64, f64)) -> ProjectDoc {
    let mut doc = ProjectDoc::empty("p", "P");
    doc.parts = serde_json::from_value(json!([
        part("alpha/T", 4.2, 14.4, 161.86989764584402),
        part("alpha/S", 2.0, 5.0, 25.0),
        part("local/P", 3.0, 4.0, 40.0),
        part("free/Q", 0.0, 0.0, 0.0),
        part("free/R", 1.0, 1.0, 0.0),
    ]))
    .unwrap();
    doc.boards = serde_json::from_value(json!([
        {"id": "alpha", "name": "Alpha", "partIds": ["alpha/T", "alpha/S"],
         "outlineIds": [], "netIds": [], "thickness": 1.6},
        {"id": "beta", "name": "Beta", "partIds": [],
         "outlineIds": [], "netIds": [], "thickness": 1.6}
    ]))
    .unwrap();
    doc.hardware = Some(
        serde_json::from_value(json!({
            "instances": [
                {"id": "alpha-instance", "name": "A", "boardId": "alpha", "half": "left",
                 "role": "primary", "flipped": false, "controllerPartId": null, "mechanical": null},
                {"id": "beta-instance", "name": "B", "boardId": "beta", "half": "right",
                 "role": "secondary", "flipped": true, "controllerPartId": null, "mechanical": null}
            ],
            "pairs": [{
                "id": "pair/A",
                "members": ["alpha-instance", "beta-instance"],
                "mapping": {"at": {"x": translation.0, "y": translation.1},
                            "rotation": 36.86989764584402},
                "construction": {
                    "method": "printed", "architecture": {"kind": "tray", "profile": "recessed"},
                    "plateThickness": 1.5, "plateFoamThickness": 0.0, "bottomFoamThickness": 0.0,
                    "bottomThickness": 1.5, "plateToPcb": 5.0, "wallThickness": 2.0,
                    "clearance": 0.2
                },
                "constructionSource": "alpha-instance",
                "halves": {
                    "sourceBoardId": "alpha", "mirrorBoardId": "beta"
                }
            }]
        }))
        .unwrap(),
    );
    doc.mirrored_pairs = serde_json::from_value(json!([{
        "id": "pair/A",
        "source": {"kind": "secondBoard", "id": "alpha"},
        "destination": {"kind": "secondBoard", "id": "beta"},
        "mapping": {"at": {"x": translation.0, "y": translation.1},
                    "rotation": 36.86989764584402},
        "overrides": []
    }]))
    .unwrap();
    doc
}

fn pose_of(doc: &ProjectDoc, id: &str) -> Pose2 {
    doc.parts
        .iter()
        .find(|part| part.id == id)
        .or_else(|| boardstudio_model::mirrored_half::local_part(doc, id))
        .unwrap()
        .pose
}

fn assert_pose(doc: &ProjectDoc, id: &str, x: f64, y: f64, rotation: f64) {
    let actual = pose_of(doc, id);
    assert!(
        (actual.at.x - x).abs() < TOLERANCE
            && (actual.at.y - y).abs() < TOLERANCE
            && (actual.rotation - rotation).abs() < TOLERANCE,
        "{id} is {actual:?}, expected ({x}, {y}) heading {rotation}"
    );
}

fn part_endpoint(id: &str) -> ConstraintEndpoint {
    ConstraintEndpoint::Part { part_id: id.into() }
}

fn linked(source: &str, mirror: &str) -> ConstraintEndpoint {
    ConstraintEndpoint::LinkedMirror {
        pair_id: "pair/A".into(),
        source_part_id: source.into(),
        mirror_part_id: mirror.into(),
    }
}

#[test]
fn framed_mirror_endpoints_resolve_to_authored_views_with_literal_offset() {
    let doc = document((20.0, -7.0));
    let record = framed(
        "durable/constraint-7",
        linked("alpha/S", MIRROR_S),
        linked("alpha/T", MIRROR_T),
        offset_5_neg2(),
    );
    let Constraint::Framed {
        id,
        source,
        target,
        relation,
    } = record;

    assert_eq!(id, "durable/constraint-7");
    assert_eq!(source, linked("alpha/S", MIRROR_S));
    assert_eq!(target, linked("alpha/T", MIRROR_T));
    assert_eq!(
        relation,
        ConstraintRelation::Offset {
            offset: Vec2 { x: 5.0, y: -2.0 },
            rotation: 15.0,
        }
    );
    let resolved_source =
        super::endpoints::resolve_endpoint(&doc, &id, super::endpoints::Side::Source, &source)
            .unwrap();
    let resolved_target =
        super::endpoints::resolve_endpoint(&doc, &id, super::endpoints::Side::Target, &target)
            .unwrap();
    assert_eq!(resolved_source.authoritative_id, "alpha/S");
    assert_eq!(resolved_target.authoritative_id, "alpha/T");
}

#[test]
fn a_stored_framed_binding_is_preserved_verbatim() {
    let record = Constraint::Framed {
        id: "durable/stale-binding".into(),
        source: part_endpoint("local/P"),
        target: linked("alpha/S", "beta/T"),
        relation: offset_5_neg2(),
    };

    assert_eq!(
        record.clone(),
        Constraint::Framed {
            id: "durable/stale-binding".into(),
            source: part_endpoint("local/P"),
            target: linked("alpha/S", "beta/T"),
            relation: offset_5_neg2(),
        }
    );
}

fn framed(
    id: &str,
    source: ConstraintEndpoint,
    target: ConstraintEndpoint,
    relation: ConstraintRelation,
) -> Constraint {
    Constraint::Framed {
        id: id.into(),
        source,
        target,
        relation,
    }
}

fn offset_5_neg2() -> ConstraintRelation {
    ConstraintRelation::Offset {
        offset: Vec2 { x: 5.0, y: -2.0 },
        rotation: 15.0,
    }
}

fn set_at(doc: &mut ProjectDoc, id: &str, x: f64, y: f64) {
    doc.parts
        .iter_mut()
        .find(|part| part.id == id)
        .unwrap()
        .pose
        .at = Vec2 { x, y };
}

fn set_heading(doc: &mut ProjectDoc, id: &str, rotation: f64) {
    doc.parts
        .iter_mut()
        .find(|part| part.id == id)
        .unwrap()
        .pose
        .rotation = rotation;
}

fn framed_offset(id: &str, source: &str, target: &str, x: f64, y: f64) -> Constraint {
    framed(
        id,
        part_endpoint(source),
        part_endpoint(target),
        ConstraintRelation::Offset {
            offset: Vec2 { x, y },
            rotation: 0.0,
        },
    )
}

#[test]
fn a_slanted_axis_reflects_an_ordinary_part_to_the_literal_oracle() {
    let mut doc = document((20.0, -7.0));
    let relation = ConstraintRelation::MirrorLine {
        at: Vec2 { x: 1.0, y: -2.0 },
        angle: 53.13010235415598,
    };
    doc.constraints.push(framed(
        "c/slant",
        part_endpoint("alpha/S"),
        part_endpoint("free/Q"),
        relation,
    ));
    let changed = super::resolve(&mut doc).unwrap();
    assert_eq!(changed, vec!["free/Q"]);
    assert_pose(&doc, "free/Q", 7.44, 0.92, 81.26020470831196);
}

#[test]
fn a_local_source_drives_the_authority_of_a_linked_target_in_its_authored_direction() {
    let mut doc = document((20.0, -7.0));
    set_at(&mut doc, "alpha/T", 0.0, 0.0);
    doc.constraints.push(framed(
        "c/mixed",
        part_endpoint("local/P"),
        linked("alpha/T", MIRROR_T),
        offset_5_neg2(),
    ));
    super::resolve(&mut doc).unwrap();
    // The visible target is (8, 2) heading 55; its authority is F^-1 of that.
    assert_pose(&doc, "alpha/T", 4.2, 14.4, 161.86989764584402);

    // One fixed canonical offset cannot hold: moving L moves T by a different vector.
    set_at(&mut doc, "local/P", 4.0, 6.0);
    super::resolve(&mut doc).unwrap();
    assert_pose(&doc, "alpha/T", 2.2, 15.4, 161.86989764584402);
}

#[test]
fn the_pair_translation_is_read_live_not_frozen_in_the_endpoint() {
    let mut doc = document((22.0, -8.0));
    doc.constraints.push(framed(
        "c/mixed",
        part_endpoint("local/P"),
        linked("alpha/T", MIRROR_T),
        offset_5_neg2(),
    ));
    super::resolve(&mut doc).unwrap();
    // The visible target stays at (8, 2); its authority moves with the translation.
    assert_pose(&doc, "alpha/T", 5.2, 16.4, 161.86989764584402);
}

#[test]
fn a_linked_source_drives_a_local_target() {
    let mut doc = document((20.0, -7.0));
    doc.constraints.push(framed(
        "c/out",
        linked("alpha/S", MIRROR_S),
        part_endpoint("local/P"),
        offset_5_neg2(),
    ));
    super::resolve(&mut doc).unwrap();
    assert_pose(&doc, "local/P", 20.4, -6.2, 206.86989764584402);
    set_at(&mut doc, "alpha/S", 3.0, 7.0);
    super::resolve(&mut doc).unwrap();
    assert_pose(&doc, "local/P", 18.4, -5.2, 206.86989764584402);
}

#[test]
fn framed_records_share_one_graph() {
    let mut doc = document((20.0, -7.0));
    // free/R follows the framed result of free/Q through a framed offset.
    doc.constraints
        .push(framed_offset("legacy", "free/Q", "free/R", 1.0, 2.0));
    doc.constraints.push(framed(
        "c/mixed",
        part_endpoint("local/P"),
        part_endpoint("free/Q"),
        offset_5_neg2(),
    ));
    super::resolve(&mut doc).unwrap();
    assert_pose(&doc, "free/Q", 8.0, 2.0, 55.0);
    assert_pose(&doc, "free/R", 9.0, 4.0, 55.0);
}

fn refuses(doc: &mut ProjectDoc, records: &[Constraint], needle: &str) {
    doc.constraints.extend(records.iter().cloned());
    let before = doc.clone();
    let message = super::resolve(doc).unwrap_err();
    assert!(message.contains(needle), "{message:?} lacks {needle:?}");
    assert_eq!(*doc, before, "a refusal changed the document");
}

#[test]
fn bindings_that_do_not_match_a_live_derivation_are_refused_atomically() {
    // Stale: beta/S is not the derived mirror of alpha/T.
    refuses(
        &mut document((20.0, -7.0)),
        &[framed(
            "c",
            part_endpoint("local/P"),
            linked("alpha/T", "beta/S"),
            offset_5_neg2(),
        )],
        "derived mirror",
    );
    // Unknown pair.
    let mut unknown = linked("alpha/T", MIRROR_T);
    if let ConstraintEndpoint::LinkedMirror { pair_id, .. } = &mut unknown {
        *pair_id = "pair/none".into();
    }
    refuses(
        &mut document((20.0, -7.0)),
        &[framed(
            "c",
            part_endpoint("local/P"),
            unknown,
            offset_5_neg2(),
        )],
        "pair/none",
    );
    // Missing part.
    refuses(
        &mut document((20.0, -7.0)),
        &[framed(
            "c",
            part_endpoint("ghost"),
            part_endpoint("free/Q"),
            offset_5_neg2(),
        )],
        "missing",
    );
    // A Part endpoint cannot name a part that a linked mirror owns.
    refuses(
        &mut document((20.0, -7.0)),
        &[framed(
            "c",
            part_endpoint("local/P"),
            part_endpoint(MIRROR_T),
            offset_5_neg2(),
        )],
        "linked mirror",
    );
}

fn with_override(state: &str) -> ProjectDoc {
    let mut doc = document((20.0, -7.0));
    let override_state = match state {
        "local" => {
            let local: serde_json::Value =
                serde_json::from_value(json!(part(MIRROR_T, 8.0, 2.0, 55.0))).unwrap();
            let local_part: crate::model::Part = serde_json::from_value(json!({
                "id": MIRROR_T,
                "definitionId": local["definitionId"],
                "reference": local["reference"],
                "pose": local["pose"],
                "side": local["side"]
            }))
            .unwrap();
            json!({"kind": "local", "payload": local_part})
        }
        _ => json!({"kind": "omitted"}),
    };
    doc.mirrored_pairs[0].overrides = serde_json::from_value(json!([
        {"sourceId": "alpha/T", "state": override_state}
    ]))
    .unwrap();
    doc
}

#[test]
fn local_and_omitted_mirrors_cannot_be_addressed_as_linked() {
    for state in ["local", "omitted"] {
        refuses(
            &mut with_override(state),
            &[framed(
                "c",
                part_endpoint("local/P"),
                linked("alpha/T", MIRROR_T),
                offset_5_neg2(),
            )],
            state,
        );
    }
}

#[test]
fn a_local_mirror_is_an_ordinary_part_endpoint() {
    let mut doc = with_override("local");
    doc.constraints.push(framed(
        "c",
        part_endpoint("local/P"),
        part_endpoint(MIRROR_T),
        offset_5_neg2(),
    ));
    super::resolve(&mut doc).unwrap();
    assert_pose(&doc, MIRROR_T, 8.0, 2.0, 55.0);
}

#[test]
fn two_visible_targets_sharing_one_authority_are_refused() {
    let mut doc = document((20.0, -7.0));
    doc.constraints
        .push(framed_offset("legacy", "free/Q", "alpha/T", 0.0, 0.0));
    refuses(
        &mut doc,
        &[framed(
            "c",
            part_endpoint("local/P"),
            linked("alpha/T", MIRROR_T),
            offset_5_neg2(),
        )],
        "multiple constraints",
    );
}

#[test]
fn cycles_through_an_alias_are_refused() {
    // Source and target are different visible IDs of one authority.
    refuses(
        &mut document((20.0, -7.0)),
        &[framed(
            "c",
            linked("alpha/T", MIRROR_T),
            part_endpoint("alpha/T"),
            offset_5_neg2(),
        )],
        "cycle",
    );
    // A two-node cycle through two framed records.
    let mut doc = document((20.0, -7.0));
    doc.constraints
        .push(framed_offset("legacy", "alpha/T", "free/Q", 0.0, 0.0));
    refuses(
        &mut doc,
        &[framed(
            "c",
            part_endpoint("free/Q"),
            linked("alpha/T", MIRROR_T),
            offset_5_neg2(),
        )],
        "cycle",
    );
}

#[test]
fn non_finite_and_duplicate_records_are_refused() {
    let bad_axis = ConstraintRelation::MirrorLine {
        at: Vec2 {
            x: 0.0,
            y: f64::INFINITY,
        },
        angle: 10.0,
    };
    refuses(
        &mut document((20.0, -7.0)),
        &[framed(
            "c",
            part_endpoint("alpha/S"),
            part_endpoint("free/Q"),
            bad_axis,
        )],
        "non-finite",
    );
    refuses(
        &mut document((20.0, -7.0)),
        &[
            framed(
                "c",
                part_endpoint("alpha/S"),
                part_endpoint("free/Q"),
                offset_5_neg2(),
            ),
            framed(
                "c",
                part_endpoint("alpha/S"),
                part_endpoint("free/R"),
                offset_5_neg2(),
            ),
        ],
        "Duplicate or empty",
    );
}

#[test]
fn an_unrelated_part_is_left_alone() {
    let mut doc = document((20.0, -7.0));
    let before = pose_of(&doc, "free/R");
    doc.constraints.push(framed(
        "c",
        part_endpoint("local/P"),
        linked("alpha/T", MIRROR_T),
        offset_5_neg2(),
    ));
    super::resolve(&mut doc).unwrap();
    assert_eq!(pose_of(&doc, "free/R"), before);
}

/// Framed relations keep the same arithmetic through the shared graph. Axis-aligned
/// mirrors also have an independent bit pin in relation.rs.
#[test]
fn framed_relations_keep_exact_target_bits() {
    let stored = |kind: usize| match kind {
        0 => ConstraintRelation::Offset {
            offset: Vec2 { x: 10.0, y: 2.0 },
            rotation: 5.0,
        },
        1 => ConstraintRelation::PartOffset {
            offset: Vec2 { x: 10.0, y: 2.0 },
            rotation: 5.0,
        },
        2 => ConstraintRelation::MirrorLine {
            at: Vec2 { x: -3.5, y: 0.0 },
            angle: 90.0,
        },
        _ => ConstraintRelation::MirrorLine {
            at: Vec2 { x: 0.0, y: 4.25 },
            angle: 0.0,
        },
    };
    for kind in 0..4 {
        for (x, y, heading) in [(2.0, 5.0, 25.0), (-7.5, 3.0, 200.0), (0.0, 0.0, -90.0)] {
            let mut by_store = document((20.0, -7.0));
            set_at(&mut by_store, "alpha/S", x, y);
            set_heading(&mut by_store, "alpha/S", heading);
            let mut by_relation = by_store.clone();

            by_store.constraints.push(framed(
                "c",
                part_endpoint("alpha/S"),
                part_endpoint("free/Q"),
                stored(kind),
            ));
            super::resolve(&mut by_store).unwrap();

            by_relation.constraints.push(framed(
                "c",
                part_endpoint("alpha/S"),
                part_endpoint("free/Q"),
                stored(kind),
            ));
            super::resolve(&mut by_relation).unwrap();

            let expected = pose_of(&by_store, "free/Q");
            let actual = pose_of(&by_relation, "free/Q");
            assert_eq!(
                (
                    actual.at.x.to_bits(),
                    actual.at.y.to_bits(),
                    actual.rotation.to_bits()
                ),
                (
                    expected.at.x.to_bits(),
                    expected.at.y.to_bits(),
                    expected.rotation.to_bits()
                ),
                "kind {kind}, source ({x}, {y}) heading {heading}"
            );
        }
    }
}

#[test]
fn persisted_framed_constraints_solve_through_the_stored_document_path() {
    let mut doc = document((20.0, -7.0));
    doc.constraints.push(Constraint::Framed {
        id: "durable/framed".into(),
        source: part_endpoint("local/P"),
        target: linked("alpha/T", MIRROR_T),
        relation: offset_5_neg2(),
    });

    super::resolve(&mut doc).unwrap();

    assert_pose(&doc, "alpha/T", 4.2, 14.4, 161.86989764584402);
}

#[test]
fn a_persisted_framed_constraint_with_a_stale_binding_is_refused_atomically() {
    let mut doc = document((20.0, -7.0));
    doc.constraints.push(Constraint::Framed {
        id: "durable/stale".into(),
        source: part_endpoint("local/P"),
        target: linked("alpha/T", "beta/S"),
        relation: offset_5_neg2(),
    });

    refuses(&mut doc, &[], "derived mirror");
}

/// The derived mirror id of `source` through the beta-authored inverse pair.
const INVERSE_MIRROR_T: &str = "6/pair/A/part/beta/T";

#[test]
fn a_pair_whose_construction_source_is_its_second_member_uses_the_inverse_map() {
    let mut doc = document((20.0, -7.0));
    // beta is now the authored half: beta/T owns the geometry and its derived
    // mirror lives on alpha.
    doc.parts = serde_json::from_value(json!([
        part("beta/T", 8.0, 2.0, 55.0),
        part("local/P", 3.0, 4.0, 40.0),
        part("free/Q", 0.0, 0.0, 0.0),
        part("free/R", 1.0, 1.0, 0.0),
    ]))
    .unwrap();
    doc.boards = serde_json::from_value(json!([
        {"id": "alpha", "name": "Alpha", "partIds": [],
         "outlineIds": [], "netIds": [], "thickness": 1.6},
        {"id": "beta", "name": "Beta", "partIds": ["beta/T"],
         "outlineIds": [], "netIds": [], "thickness": 1.6}
    ]))
    .unwrap();
    let pair = &mut doc.hardware.as_mut().unwrap().pairs[0];
    pair.construction_source = "beta-instance".into();
    let halves = pair.halves.as_mut().unwrap();
    halves.source_board_id = "beta".into();
    halves.mirror_board_id = "alpha".into();
    doc.mirrored_pairs = serde_json::from_value(json!([{
        "id": "pair/A",
        "source": {"kind": "secondBoard", "id": "beta"},
        "destination": {"kind": "secondBoard", "id": "alpha"},
        "mapping": {"at": {"x": 20.0, "y": -7.0}, "rotation": 36.86989764584402},
        "overrides": []
    }]))
    .unwrap();
    set_at(&mut doc, "beta/T", 0.0, 0.0);
    doc.constraints.push(framed(
        "c/inverse",
        part_endpoint("local/P"),
        linked("beta/T", INVERSE_MIRROR_T),
        offset_5_neg2(),
    ));
    super::resolve(&mut doc).unwrap();
    // The visible target is (8, 2) heading 55 in the mirror frame; its authority is the
    // stored map applied forward: F(8, 2) = (12.4, -10.2).
    assert_pose(&doc, "beta/T", 12.4, -10.2, 161.86989764584402);
}

// ---- matrix keys and companions -------------------------------------------------------

const KEY: &str = "matrix/alpha-m/r0c0";
const COMPANION: &str = "matrix/alpha-m/r0c0/diode";
/// Derived matrix ids through pair/A: `mirror_706169722f41_alpha-m`.
const MIRROR_KEY: &str = "matrix/mirror_706169722f41_alpha-m/r0c0";
const MIRROR_COMPANION: &str = "matrix/mirror_706169722f41_alpha-m/r0c0/diode";

/// Key K = (2, 5) heading 0 and its companion C = (4, 8) heading 30 on the alpha half, with
/// their mirrors on beta. `definition` is the companion's definition, `mode` the pair's
/// companion placement and `tweak` the item's adjustment (u, v, w).
fn matrix_document(definition: &str, mode: &str, tweak: Option<(f64, f64, f64)>) -> ProjectDoc {
    let mut doc = document((20.0, -7.0));
    doc.definitions = serde_json::from_value(json!([
        {"id": "key", "name": "Key", "kind": "switch", "courtyard": [], "pads": []},
        {"id": "diode", "name": "Diode", "kind": "passive", "courtyard": [], "pads": []},
        {"id": "kicad:marbastlib/STAB_MX_2u", "name": "Stabiliser", "kind": "passive",
         "courtyard": [], "pads": []}
    ]))
    .unwrap();
    doc.parts = serde_json::from_value(json!([
        part(KEY, 2.0, 5.0, 0.0),
        part(COMPANION, 4.0, 8.0, 30.0),
        part("local/P", 3.0, 4.0, 40.0),
        part("free/Q", 0.0, 0.0, 0.0),
    ]))
    .unwrap();
    doc.matrices = serde_json::from_value(json!([
        {"id": "alpha-m", "rows": 1, "columns": 1, "pitch": {"x": 19, "y": 19},
         "origin": {"x": 2, "y": 5}, "definitionId": "key", "boardId": "alpha",
         "partIds": [KEY, COMPANION],
         "cells": [{"row": 0, "column": 0, "enabled": true, "assemblies": [
             {"id": "diode", "definitionId": definition,
              "offset": {"x": 2.0, "y": 3.0}, "rotation": 30.0}]}]}
    ]))
    .unwrap();
    doc.boards = serde_json::from_value(json!([
        {"id": "alpha", "name": "Alpha", "partIds": [KEY, COMPANION],
         "outlineIds": [], "netIds": [], "thickness": 1.6},
        {"id": "beta", "name": "Beta", "partIds": [],
         "outlineIds": [], "netIds": [], "thickness": 1.6}
    ]))
    .unwrap();
    let halves = doc.hardware.as_mut().unwrap().pairs[0]
        .halves
        .as_mut()
        .unwrap();
    halves.companion_mode = serde_json::from_value(json!(mode)).unwrap();
    if let Some((u, v, w)) = tweak {
        doc.mirrored_pairs[0].overrides = serde_json::from_value(json!([
            {"sourceId": COMPANION, "state": {"kind": "companionPose",
             "payload": {"at": {"x": u, "y": v}, "rotation": w}}}
        ]))
        .unwrap();
    }
    doc
}

#[test]
fn a_local_part_drives_a_linked_key_through_the_key_projection() {
    let mut doc = matrix_document("diode", "literal-mirror", None);
    doc.constraints.push(framed(
        "c/key",
        part_endpoint("local/P"),
        linked(KEY, MIRROR_KEY),
        offset_5_neg2(),
    ));
    super::resolve(&mut doc).unwrap();
    // The visible key is (8, 2) heading 55: its authority is F^-1(8, 2) with heading
    // theta - 55, with no independent half turn.
    assert_pose(&doc, KEY, 4.2, 14.4, -18.13010235415598);
}

#[test]
fn a_linked_key_drives_a_local_part() {
    let mut doc = matrix_document("diode", "literal-mirror", None);
    set_heading(&mut doc, KEY, 25.0);
    doc.constraints.push(framed(
        "c/out",
        linked(KEY, MIRROR_KEY),
        part_endpoint("free/Q"),
        offset_5_neg2(),
    ));
    super::resolve(&mut doc).unwrap();
    // The visible key is (15.4, -4.2) heading theta - 25 = 11.8699.
    assert_pose(&doc, "free/Q", 20.4, -6.2, 26.86989764584402);
}

#[test]
fn a_local_part_drives_a_linked_companion_by_each_placement_rule() {
    // (definition, pair mode, tweak, authority x, y, heading)
    let cases = [
        // Literal: authority is F^-1 of the visible pose, heading theta - 55.
        (
            "diode",
            "literal-mirror",
            None,
            4.2,
            14.4,
            -18.13010235415598,
        ),
        // Duplicate: key-local pose is kept, so the key (2, 5) heading 0 is the origin.
        (
            "diode",
            "duplicate-position",
            None,
            -0.2,
            14.4,
            18.13010235415598,
        ),
    ];
    for (definition, mode, tweak, x, y, heading) in cases {
        let mut doc = matrix_document(definition, mode, tweak);
        doc.constraints.push(framed(
            "c/companion",
            part_endpoint("local/P"),
            linked(COMPANION, MIRROR_COMPANION),
            offset_5_neg2(),
        ));
        super::resolve(&mut doc).unwrap();
        // The explicit relation outranks the companion's implicit placement on its key.
        assert_pose(&doc, COMPANION, x, y, heading);
    }
}

#[test]
fn a_linked_companion_drives_a_local_part_under_tweak_and_stabiliser_rules() {
    // Tweaked literal (1, -2, 7): visible (14, -4) heading 13.8699, then offset (5, -2) / 15.
    let mut tweaked = matrix_document("diode", "literal-mirror", Some((1.0, -2.0, 7.0)));
    let record = framed(
        "c/out",
        linked(COMPANION, MIRROR_COMPANION),
        part_endpoint("free/Q"),
        offset_5_neg2(),
    );
    tweaked.constraints.push(record.clone());
    super::resolve(&mut tweaked).unwrap();
    assert_pose(&tweaked, "free/Q", 19.0, -6.0, 28.86989764584402);

    // A stabiliser keeps its world heading 30: visible (12, -3) heading 30.
    let mut stabiliser = matrix_document("kicad:marbastlib/STAB_MX_2u", "duplicate-position", None);
    stabiliser.constraints.push(record);
    super::resolve(&mut stabiliser).unwrap();
    assert_pose(&stabiliser, "free/Q", 17.0, -5.0, 45.0);
}

#[test]
fn a_cycle_through_a_companion_and_its_key_is_refused_atomically() {
    // The key is driven from the companion, and the companion's projection reads the key.
    let mut doc = matrix_document("diode", "literal-mirror", None);
    let records = [
        framed(
            "c/companion",
            part_endpoint("local/P"),
            linked(COMPANION, MIRROR_COMPANION),
            offset_5_neg2(),
        ),
        framed(
            "c/key",
            part_endpoint(COMPANION),
            part_endpoint(KEY),
            offset_5_neg2(),
        ),
    ];
    refuses(&mut doc, &records, "cycle");
}

// ---- the shared authoritative-target lookup -------------------------------------------

#[test]
fn the_driving_record_is_found_through_either_half_of_a_linked_pair() {
    let mut doc = document((20.0, -7.0));
    doc.constraints
        .push(framed_offset("c/legacy", "free/Q", "alpha/T", 1.0, 2.0));
    for asked in ["alpha/T", MIRROR_T] {
        let found = doc.constraint_driving_part(asked).unwrap();
        assert_eq!(found.map(Constraint::id), Some("c/legacy"), "{asked}");
    }
    assert_eq!(doc.constraint_driving_part("free/R").unwrap(), None);
    assert_eq!(doc.constraint_driving_part("local/P").unwrap(), None);
}

#[test]
fn the_driving_lookup_refuses_a_stale_explicit_mirror_binding() {
    let mut doc = document((20.0, -7.0));
    doc.constraints.push(Constraint::Framed {
        id: "c/stale-binding".into(),
        source: part_endpoint("local/P"),
        target: linked("alpha/S", MIRROR_T),
        relation: offset_5_neg2(),
    });

    let message = doc.constraint_driving_part(MIRROR_T).unwrap_err();

    assert!(
        message.contains("is not the derived mirror") && message.contains("pair/A"),
        "{message}"
    );

    let message = doc.constraint_driving_part("alpha/S").unwrap_err();

    assert!(
        message.contains("is not the derived mirror") && message.contains("pair/A"),
        "{message}"
    );
}

#[test]
fn a_local_mirror_is_its_own_authority_for_the_lookup() {
    let mut doc = with_override("local");
    doc.constraints
        .push(framed_offset("c/legacy", "free/Q", "alpha/T", 1.0, 2.0));
    assert_eq!(super::driving_constraint(&doc, MIRROR_T).unwrap(), None);
    assert!(
        super::driving_constraint(&doc, "alpha/T")
            .unwrap()
            .is_some()
    );
}

#[test]
fn two_records_on_one_authority_are_a_located_error_not_a_guess() {
    let mut doc = document((20.0, -7.0));
    doc.constraints
        .push(framed_offset("c/one", "free/Q", "alpha/T", 1.0, 2.0));
    doc.constraints.push(framed(
        "c/two",
        part_endpoint("free/R"),
        linked("alpha/T", MIRROR_T),
        ConstraintRelation::Offset {
            offset: Vec2 { x: 1.0, y: 2.0 },
            rotation: 0.0,
        },
    ));
    let message = super::driving_constraint(&doc, MIRROR_T).unwrap_err();
    assert!(
        message.contains("alpha/T") && message.contains("multiple constraints"),
        "{message}"
    );
}

/// Two framed IDs that resolve to one canonical target must refuse before changing
/// any pose.
#[test]
fn a_stored_pair_on_one_authority_is_a_located_solver_conflict() {
    let mut doc = document((20.0, -7.0));
    doc.constraints
        .push(framed_offset("c/one", "free/Q", "alpha/T", 1.0, 2.0));
    doc.constraints.push(framed(
        "c/two",
        part_endpoint("free/R"),
        linked("alpha/T", MIRROR_T),
        ConstraintRelation::Offset {
            offset: Vec2 { x: 1.0, y: 2.0 },
            rotation: 0.0,
        },
    ));
    assert!(super::driving_constraint(&doc, "alpha/T").is_err());
    let before = doc.clone();
    let message = super::resolve(&mut doc).unwrap_err();
    assert!(
        message.contains("alpha/T") && message.contains("multiple constraints"),
        "{message}"
    );
    assert_eq!(
        doc, before,
        "refusing a canonical conflict changed the document"
    );
}

#[test]
fn two_framed_records_on_one_authority_are_refused_by_the_solver() {
    // One framed record names the source part; the other names its visible mirror: one part.
    let mut doc = document((20.0, -7.0));
    doc.constraints.push(framed(
        "c/legacy",
        part_endpoint("free/Q"),
        linked("alpha/T", MIRROR_T),
        ConstraintRelation::Offset {
            offset: Vec2 { x: 0.0, y: 0.0 },
            rotation: 0.0,
        },
    ));
    // beta/T is a derived mirror, so the lookup, not the literal id, decides the conflict.
    refuses(
        &mut doc,
        &[framed(
            "c/framed",
            part_endpoint("local/P"),
            linked("alpha/T", MIRROR_T),
            offset_5_neg2(),
        )],
        "multiple constraints",
    );
}

// ---- parity with the placement authority, and refusals of unproduced companions --------

#[test]
fn a_companion_derive_would_never_produce_is_refused_not_projected_as_a_part() {
    let record = || {
        framed(
            "c/companion",
            part_endpoint("local/P"),
            linked(COMPANION, MIRROR_COMPANION),
            offset_5_neg2(),
        )
    };
    let mut disabled = matrix_document("diode", "literal-mirror", None);
    disabled.matrices[0].cells[0].enabled = false;
    refuses(&mut disabled, &[record()], "disabled or deleted");

    let mut deleted = matrix_document("diode", "literal-mirror", None);
    deleted.matrices[0].cells[0].deleted = true;
    refuses(&mut deleted, &[record()], "disabled or deleted");

    // The companion's key part is gone.
    let mut keyless = matrix_document("diode", "literal-mirror", None);
    keyless.parts.retain(|part| part.id != KEY);
    refuses(&mut keyless, &[record()], "key");
}

fn convert_round_trip(source: ConstraintEndpoint, target: ConstraintEndpoint) -> ProjectDoc {
    let mut doc = document((20.0, -7.0));
    doc.constraints.push(framed(
        "c/convert",
        source,
        target,
        ConstraintRelation::Offset {
            offset: Vec2 { x: 5.0, y: -2.0 },
            rotation: 15.0,
        },
    ));
    super::resolve(&mut doc).unwrap();
    doc
}

fn target_pose(doc: &ProjectDoc, id: &str) -> Pose2 {
    pose_of(doc, id)
}

#[test]
fn convert_offset_keeps_a_part_target_still() {
    use crate::model::OffsetAxes;
    let mut doc = convert_round_trip(part_endpoint("local/P"), part_endpoint("free/Q"));
    let before = target_pose(&doc, "free/Q");
    super::convert_offset(&mut doc, "c/convert", OffsetAxes::Part).unwrap();
    super::resolve(&mut doc).unwrap();
    let after = target_pose(&doc, "free/Q");
    assert!(
        (after.at.x - before.at.x).abs() < TOLERANCE
            && (after.at.y - before.at.y).abs() < TOLERANCE
            && (after.rotation - before.rotation).abs() < TOLERANCE,
        "part target moved {before:?} -> {after:?}"
    );
    super::convert_offset(&mut doc, "c/convert", OffsetAxes::Board).unwrap();
    super::resolve(&mut doc).unwrap();
    let back = target_pose(&doc, "free/Q");
    assert!(
        (back.at.x - before.at.x).abs() < TOLERANCE
            && (back.at.y - before.at.y).abs() < TOLERANCE
            && (back.rotation - before.rotation).abs() < TOLERANCE,
        "part target moved on the way back {before:?} -> {back:?}"
    );
}

#[test]
fn convert_offset_keeps_a_linked_mirror_target_still() {
    use crate::model::OffsetAxes;
    let mut doc = convert_round_trip(part_endpoint("local/P"), linked("alpha/T", MIRROR_T));
    let before_authority = target_pose(&doc, "alpha/T");
    super::convert_offset(&mut doc, "c/convert", OffsetAxes::Part).unwrap();
    super::resolve(&mut doc).unwrap();
    let after_authority = target_pose(&doc, "alpha/T");
    assert!(
        (after_authority.at.x - before_authority.at.x).abs() < TOLERANCE
            && (after_authority.at.y - before_authority.at.y).abs() < TOLERANCE
            && (after_authority.rotation - before_authority.rotation).abs() < TOLERANCE,
        "linked target moved {before_authority:?} -> {after_authority:?}"
    );
    super::convert_offset(&mut doc, "c/convert", OffsetAxes::Board).unwrap();
    super::resolve(&mut doc).unwrap();
    let back_authority = target_pose(&doc, "alpha/T");
    assert!(
        (back_authority.at.x - before_authority.at.x).abs() < TOLERANCE
            && (back_authority.at.y - before_authority.at.y).abs() < TOLERANCE
            && (back_authority.rotation - before_authority.rotation).abs() < TOLERANCE,
        "linked target moved on the way back"
    );
}

#[test]
fn convert_offset_keeps_a_linked_mirror_source_still() {
    use crate::model::OffsetAxes;
    let mut doc = convert_round_trip(linked("alpha/S", MIRROR_S), part_endpoint("local/P"));
    let before = target_pose(&doc, "local/P");
    super::convert_offset(&mut doc, "c/convert", OffsetAxes::Part).unwrap();
    super::resolve(&mut doc).unwrap();
    let after = target_pose(&doc, "local/P");
    assert!(
        (after.at.x - before.at.x).abs() < TOLERANCE
            && (after.at.y - before.at.y).abs() < TOLERANCE
            && (after.rotation - before.rotation).abs() < TOLERANCE,
        "linked source conversion moved the target {before:?} -> {after:?}"
    );
}

#[test]
fn convert_offset_keeps_a_rotated_local_mirror_target_still() {
    use crate::model::OffsetAxes;
    let mut doc = with_override("local");
    // Rotate the local mirror target: conversion must use its live view.
    for pair in &mut doc.mirrored_pairs {
        for item in &mut pair.overrides {
            if item.source_id == "alpha/T"
                && let boardstudio_model::mirrored_half::MirrorOverride::Local(part) =
                    &mut item.state
            {
                part.pose.rotation = 125.0;
                part.pose.at = Vec2 { x: -3.0, y: 9.0 };
            }
        }
    }
    let _ = MIRROR_T;
    doc.constraints.push(framed(
        "c/convert",
        part_endpoint("local/P"),
        part_endpoint(MIRROR_T),
        ConstraintRelation::Offset {
            offset: Vec2 { x: 5.0, y: -2.0 },
            rotation: 15.0,
        },
    ));
    super::resolve(&mut doc).unwrap();
    let before = pose_of(&doc, MIRROR_T);
    super::convert_offset(&mut doc, "c/convert", OffsetAxes::Part).unwrap();
    super::resolve(&mut doc).unwrap();
    let after = pose_of(&doc, MIRROR_T);
    assert!(
        (after.at.x - before.at.x).abs() < TOLERANCE
            && (after.at.y - before.at.y).abs() < TOLERANCE
            && (after.rotation - before.rotation).abs() < TOLERANCE,
        "rotated local target moved {before:?} -> {after:?}"
    );
    super::convert_offset(&mut doc, "c/convert", OffsetAxes::Board).unwrap();
    super::resolve(&mut doc).unwrap();
    let back = pose_of(&doc, MIRROR_T);
    assert!(
        (back.at.x - before.at.x).abs() < TOLERANCE
            && (back.at.y - before.at.y).abs() < TOLERANCE
            && (back.rotation - before.rotation).abs() < TOLERANCE,
        "rotated local target moved on the way back"
    );
}

#[test]
fn convert_offset_preserves_negative_zero_rotation_bits() {
    use crate::model::OffsetAxes;
    let mut doc = document((20.0, -7.0));
    doc.constraints.push(framed(
        "c/neg-zero",
        part_endpoint("local/P"),
        part_endpoint("free/Q"),
        ConstraintRelation::Offset {
            offset: Vec2 { x: 5.0, y: -2.0 },
            rotation: -0.0,
        },
    ));
    super::resolve(&mut doc).unwrap();
    for axes in [OffsetAxes::Part, OffsetAxes::Board] {
        super::convert_offset(&mut doc, "c/neg-zero", axes).unwrap();
        let Some((_, rotation)) = doc.constraints[0].offset_numbers() else {
            panic!("converted offset must still carry offset numbers");
        };
        assert_eq!(rotation.to_bits(), (-0.0_f64).to_bits());
    }
}
