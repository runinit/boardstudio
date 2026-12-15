use super::*;
use crate::mechanical::change::{
    GasketSupportChange, MagneticRailChange, MechanicalChange, MechanicalDimension,
    MechanicalFeatureCorrespondence, MountChange, MountCollection, OpeningChange, PairChange,
    PartMountingChange, ProcessChange,
};
use crate::mechanical::{effective_inputs, features};
use crate::model::{
    HardwareTransport, MechanicalConfiguration, MechanicalConstructionOwnership,
    MechanicalFeatureKind, MechanicalFeatureMember, MechanicalFeatureState, MechanicalFeatureValue,
    MechanicalMirrorPair, MountKind, PhysicalBoardInstance, Vec2,
};
use crate::test_support::*;
use serde_json::json;

/// The same configuration with absent closure mounts, for initialization tests.
fn configuration_without_closures() -> MechanicalConfiguration {
    let mut configuration = edit_configuration();
    configuration.closure_mounts = None;
    configuration
}

/// The normalized bundled mounting-hole catalogue entry projection expects.
fn document() -> ProjectDoc {
    let mut document = switch_document(vec![], vec![]);
    document.mechanical = Some(edit_configuration());
    document
}

/// A board whose outline yields at least one suggested closure mount.
fn document_with_outline() -> ProjectDoc {
    let mut document = document();
    document.outline.push(OutlineFeature::Rect {
        anchor_part_id: None,
        id: "outline".into(),
        center: Vec2 { x: 0.0, y: 0.0 },
        size: Vec2 { x: 80.0, y: 60.0 },
        radius: 0.0,
        rotation: None,
        operation: Operation::Add,
    });
    document.boards[0].outline_ids = vec!["outline".into()];
    document.mechanical = Some(configuration_without_closures());
    document
}

fn instance_target() -> MechanicalTarget {
    MechanicalTarget::Instance {
        instance_id: "left".into(),
    }
}

fn apply_edit(
    doc: &mut ProjectDoc,
    target: MechanicalTarget,
    change: MechanicalChange,
    with_template: bool,
) -> Result<Vec<String>, String> {
    apply(
        doc,
        &[],
        &MechanicalEdit {
            target,
            change,
            mounting_hole: with_template.then(|| Box::new(mounting_hole_template())),
        },
    )
}

fn apply_change(doc: &mut ProjectDoc, change: MechanicalChange) -> Result<Vec<String>, String> {
    apply_edit(doc, board_target(), change, true)
}

fn apply_instance(doc: &mut ProjectDoc, change: MechanicalChange) -> Result<Vec<String>, String> {
    apply_edit(doc, instance_target(), change, true)
}

fn apply_plain(
    doc: &mut ProjectDoc,
    target: MechanicalTarget,
    change: MechanicalChange,
) -> Result<Vec<String>, String> {
    apply_edit(doc, target, change, false)
}

#[track_caller]
fn assert_rejected_unchanged(
    doc: &mut ProjectDoc,
    target: MechanicalTarget,
    with_template: bool,
    changes: impl IntoIterator<Item = MechanicalChange>,
) {
    let snapshot = doc.clone();
    for change in changes {
        let label = format!("{change:?}");
        assert!(
            apply_edit(doc, target.clone(), change, with_template).is_err(),
            "{label} must error"
        );
        assert_eq!(*doc, snapshot, "{label} must mutate nothing");
    }
}

#[track_caller]
fn assert_non_projecting(changes: &[MechanicalChange]) {
    for change in changes {
        assert!(!requires_projection(change), "{change:?}");
        assert!(!affects_outline(change), "{change:?}");
    }
}

fn stored(doc: &ProjectDoc) -> &MechanicalConfiguration {
    doc.mechanical.as_ref().expect("stored configuration")
}

pub(super) fn instance_config(doc: &ProjectDoc, instance_id: &str) -> MechanicalConfiguration {
    effective_inputs(
        doc,
        &[],
        &MechanicalTarget::Instance {
            instance_id: instance_id.into(),
        },
    )
    .unwrap()
    .configuration
}

#[test]
fn the_initial_switch_family_follows_generator_inference_and_part_overrides() {
    let choc = "ceoloide/switch_choc_v1_v2";
    type Generator<'a> = Option<(&'a str, serde_json::Value)>;
    let v1_params = json!({"choc_v1_support":true,"choc_v2_support":false});
    let family_document = |parts: &[(&str, &str, Option<serde_json::Value>)],
                           definitions: &[(&str, &str, Generator)]| {
        switch_document(
            parts
                .iter()
                .map(|(id, definition_id, parameters)| {
                    switch_part(id, definition_id, parameters.clone())
                })
                .collect(),
            definitions
                .iter()
                .map(|(id, kind, generator)| definition(id, kind, generator.clone()))
                .collect(),
        )
    };
    use MechanicalSwitchFamily::{ChocV1, ChocV2, Mx};
    for (doc, expected) in [
        (
            family_document(
                &[("a", "mx", None)],
                &[("mx", "switch", Some(("ceoloide/switch_mx", json!({}))))],
            ),
            Some(Mx),
        ),
        // A family-bearing generator admits a part whose kind is not a switch.
        (
            family_document(
                &[("a", "mx", None)],
                &[("mx", "controller", Some(("Ceoloide/Switch_MX", json!({}))))],
            ),
            Some(Mx),
        ),
        (
            family_document(
                &[(
                    "a",
                    "c",
                    Some(json!({"choc_v1_support":false,"choc_v2_support":true})),
                )],
                &[("c", "switch", Some((choc, v1_params.clone())))],
            ),
            Some(ChocV2),
        ),
        (
            family_document(
                &[("a", "c", None)],
                &[("c", "switch", Some((choc, json!({}))))],
            ),
            Some(ChocV1),
        ),
        (
            family_document(
                &[("a", "mx", None), ("b", "c", None)],
                &[
                    ("mx", "switch", Some(("ceoloide/switch_mx", json!({})))),
                    ("c", "switch", Some((choc, v1_params.clone()))),
                ],
            ),
            None,
        ),
        (
            family_document(
                &[("a", "c", None), ("b", "c", None)],
                &[("c", "switch", Some((choc, v1_params)))],
            ),
            Some(ChocV1),
        ),
        (
            family_document(&[("a", "s", None)], &[("s", "switch", None)]),
            None,
        ),
        (
            family_document(&[("a", "k", None)], &[("k", "controller", None)]),
            None,
        ),
    ] {
        assert_eq!(initial_switch_family(&doc, "board"), expected);
    }
}

#[test]
fn reflected_feature_installation_preserves_each_members_identity() {
    let opening = MechanicalOpening {
        id: "left-feature".into(),
        vertices: vec![MechanicalOpeningVertex {
            id: "vertex-4".into(),
            point: Vec2 { x: 2.0, y: 3.0 },
        }],
        z: 1.0,
        height: 5.0,
        next_vertex_identity: 5,
    };
    let authored_mount = mount("left-feature", 8.0, 9.0);
    let values = [
        (
            MechanicalFeatureKind::Mount,
            MechanicalFeatureValue::Mount {
                mount: authored_mount.clone(),
            },
        ),
        (
            MechanicalFeatureKind::ClosureMount,
            MechanicalFeatureValue::ClosureMount {
                closure: ClosureMount::new(ClosureMountKind::Screw, authored_mount),
            },
        ),
        (
            MechanicalFeatureKind::Opening,
            MechanicalFeatureValue::Opening { opening },
        ),
        (
            MechanicalFeatureKind::GasketSupport,
            MechanicalFeatureValue::GasketSupport {
                anchor: {
                    let mut anchor = anchor_at("left-feature", 0.25);
                    anchor.region_id = anchor.id.clone();
                    anchor.outline_key = anchor.id.clone();
                    anchor
                },
            },
        ),
        (
            MechanicalFeatureKind::MagneticRail,
            MechanicalFeatureValue::MagneticRail {
                rail: rail("left-feature", 0.25),
            },
        ),
    ];
    for (kind, value) in values {
        let mut configuration = edit_configuration();
        install_feature(&mut configuration, kind, "right-feature", &value).unwrap();
        let installed = find_feature_value(&configuration, kind, "right-feature")
            .unwrap_or_else(|| panic!("the {kind:?} counterpart must use its member identity"));
        match (&value, installed) {
            (
                MechanicalFeatureValue::Mount { mount: authored },
                MechanicalFeatureValue::Mount { mount: installed },
            ) => {
                assert_eq!(installed.id, "right-feature");
                assert_eq!(installed.at, authored.at);
                assert_eq!(installed.hole_diameter, authored.hole_diameter);
            }
            (
                MechanicalFeatureValue::ClosureMount { closure: authored },
                MechanicalFeatureValue::ClosureMount { closure: installed },
            ) => {
                assert_eq!(installed.mount.id, "right-feature");
                assert_eq!(installed.mount.at, authored.mount.at);
                assert_eq!(installed.kind, authored.kind);
                assert_eq!(installed.region_id, authored.region_id);
            }
            (
                MechanicalFeatureValue::Opening { opening: authored },
                MechanicalFeatureValue::Opening { opening: installed },
            ) => {
                assert_eq!(installed.id, "right-feature");
                assert_eq!(installed.vertices, authored.vertices);
                assert_eq!(installed.z, authored.z);
                assert_eq!(installed.height, authored.height);
                assert_eq!(
                    installed.next_vertex_identity,
                    authored.next_vertex_identity
                );
            }
            (
                MechanicalFeatureValue::GasketSupport { anchor: authored },
                MechanicalFeatureValue::GasketSupport { anchor: installed },
            ) => {
                assert_eq!(installed.id, "right-feature");
                assert_eq!(installed.region_id, authored.region_id);
                assert_eq!(installed.outline_key, authored.outline_key);
                assert_eq!(installed.anchor, authored.anchor);
            }
            (
                MechanicalFeatureValue::MagneticRail { rail: authored },
                MechanicalFeatureValue::MagneticRail { rail: installed },
            ) => {
                assert_eq!(installed.id, "right-feature");
                assert_eq!(
                    installed,
                    crate::model::MagneticRailAnchor {
                        id: installed.id.clone(),
                        ..authored.clone()
                    }
                );
            }
            _ => panic!("installation must preserve the feature kind"),
        }
        assert!(find_feature_value(&configuration, kind, "left-feature").is_none());
        let once = configuration.clone();
        install_feature(&mut configuration, kind, "right-feature", &value).unwrap();
        assert_eq!(
            configuration, once,
            "reinstallation replaces the same member"
        );
    }
}

#[test]
fn a_removed_opening_or_vertex_retires_a_later_queued_edit_without_redirecting_it() {
    // An earlier queued edit addressed to a surviving vertex must still hit
    // that vertex after a different opening was removed before it.
    let set_vertex_x = |opening_id: &str, value| {
        MechanicalChange::Opening(OpeningChange::SetVertexPosition {
            opening_id: opening_id.into(),
            vertex_id: "vertex-1".into(),
            at: crate::model::Vec2 { x: value, y: 0.0 },
        })
    };
    let mut doc = document();
    apply_change(&mut doc, MechanicalChange::Opening(OpeningChange::Add)).unwrap();
    apply_change(&mut doc, MechanicalChange::Opening(OpeningChange::Add)).unwrap();
    assert_eq!(
        stored(&doc)
            .openings
            .as_ref()
            .unwrap()
            .iter()
            .map(|opening| opening.id.as_str())
            .collect::<Vec<_>>(),
        vec!["opening-1", "opening-2"]
    );
    apply_change(&mut doc, set_vertex_x("opening-2", -4.0)).unwrap();
    apply_change(
        &mut doc,
        MechanicalChange::Opening(OpeningChange::Remove {
            opening_id: "opening-1".into(),
        }),
    )
    .unwrap();
    // The surviving opening keeps its durable id even though it is now index 0.
    assert_eq!(stored(&doc).openings.as_ref().unwrap().len(), 1);
    apply_change(&mut doc, set_vertex_x("opening-2", -9.0)).unwrap();
    let opening = &stored(&doc).openings.as_ref().unwrap()[0];
    assert_eq!(opening.id, "opening-2");
    assert_eq!(opening.vertices[0].id, "vertex-1");
    assert_eq!(opening.vertices[0].point.x, -9.0);

    // An edit whose addressed vertex or opening was removed is a Core error and mutates nothing.
    apply_change(
        &mut doc,
        MechanicalChange::Opening(OpeningChange::RemoveVertex {
            opening_id: "opening-2".into(),
            vertex_id: "vertex-1".into(),
        }),
    )
    .unwrap();
    assert_rejected_unchanged(
        &mut doc,
        board_target(),
        true,
        [
            set_vertex_x("opening-2", 5.0),
            set_vertex_x("opening-1", 5.0),
        ],
    );
}

/// Case 1: absent closure mounts initialize from the resolved assembly, and an
/// explicit `Some(vec![])` stays deliberate.
#[test]
fn absent_closure_mounts_initialize_from_the_resolved_assembly() {
    let mut doc = document_with_outline();
    assert!(stored(&doc).closure_mounts.is_none());
    let changed = apply_change(&mut doc, MechanicalChange::InitializeClosures).unwrap();
    let mounts = stored(&doc)
        .closure_mounts
        .clone()
        .expect("initialized mounts");
    assert!(!mounts.is_empty(), "the outline suggests closure mounts");
    for closure in &mounts {
        assert_eq!(closure.kind, ClosureMountKind::Screw);
        let mount = &closure.mount;
        assert!(mount.id.starts_with("auto-closure/"));
        assert_eq!(mount.kind, MountKind::Boss);
        assert_eq!(mount.hole_diameter, 2.2);
        assert_eq!(
            mount.height,
            Some(
                stored(&doc).plate_to_pcb
                    + stored(&doc).pcb_thickness
                    + stored(&doc).bottom_foam_thickness
            )
        );
    }
    assert_eq!(changed[0], "board", "the configuration owner leads");

    // Explicit empty is deliberate and never re-initialized.
    let mut deliberate = document_with_outline();
    deliberate.mechanical.as_mut().unwrap().closure_mounts = Some(vec![]);
    assert!(
        apply_change(&mut deliberate, MechanicalChange::InitializeClosures).is_err(),
        "an explicit empty collection is not eligible for initialization"
    );
    assert_eq!(stored(&deliberate).closure_mounts, Some(vec![]));
}

/// Case 5: a required projection without a template rolls back the configuration.
///
/// The stored closure mount makes the projection genuinely create a generated
/// hole, so the normalized entry is required; a change whose projected hole set is
/// empty would not need one.
#[test]
fn a_missing_required_template_rolls_back_the_configuration() {
    let mut doc = document();
    doc.mechanical.as_mut().unwrap().closure_mounts = Some(vec![ClosureMount::new(
        ClosureMountKind::Screw,
        mount("closure-1", 4.0, 0.0),
    )]);
    let before = doc.clone();
    let error = apply_plain(
        &mut doc,
        board_target(),
        MechanicalChange::Opening(OpeningChange::Add),
    )
    .unwrap_err();
    assert!(error.contains("mounting-hole"), "{error}");
    assert_eq!(doc, before, "the configuration change rolled back");
}

fn mirror_instance(id: &str, mount_x: f64) -> PhysicalBoardInstance {
    let mut mechanical = edit_configuration();
    mechanical.mounts = vec![mount("mount-1", mount_x, 3.0)];
    let mut instance = instance(
        id,
        "board",
        MechanicalConstructionOwnership::Local,
        Some(mechanical),
    );
    instance.half = id.into();
    instance
}

/// Two physical halves on one board, each with its own local mount geometry.
fn mirror_document() -> ProjectDoc {
    let mut doc = document();
    doc.hardware = Some(hardware(
        vec![mirror_instance("left", 2.0), mirror_instance("right", 7.0)],
        HardwareTransport::None,
    ));
    doc
}

fn link_pair_change(pair_id: &str, source: &str) -> MechanicalChange {
    MechanicalChange::Pair(PairChange::Link {
        pair_id: pair_id.into(),
        members: ["left".into(), "right".into()],
        mapping: pose(0.0, 0.0, 0.0),
        construction_source: source.into(),
        correspondences: vec![MechanicalFeatureCorrespondence {
            kind: MechanicalFeatureKind::Mount,
            first_feature_id: "mount-1".into(),
            second_feature_id: "mount-1".into(),
            source_instance_id: None,
        }],
    })
}

fn pairs(doc: &ProjectDoc) -> &[MechanicalMirrorPair] {
    &doc.hardware.as_ref().unwrap().pairs
}

fn stored_instance<'a>(doc: &'a ProjectDoc, id: &str) -> &'a MechanicalConfiguration {
    doc.hardware
        .as_ref()
        .unwrap()
        .instances
        .iter()
        .find(|instance| instance.id == id)
        .unwrap()
        .mechanical
        .as_ref()
        .unwrap()
}

fn ownership(doc: &ProjectDoc, id: &str) -> MechanicalConstructionOwnership {
    doc.hardware
        .as_ref()
        .unwrap()
        .instances
        .iter()
        .find(|instance| instance.id == id)
        .unwrap()
        .construction_ownership
}

fn mount_at(configuration: &MechanicalConfiguration, id: &str) -> Vec2 {
    configuration
        .mounts
        .iter()
        .find(|mount| mount.id == id)
        .unwrap()
        .at
}

/// The visible geometry a physical half shows for a mount, resolved through the
/// effective read path (pair-derived when the feature is linked).
fn visible_mount(doc: &ProjectDoc, instance_id: &str, id: &str) -> Vec2 {
    mount_at(&instance_config(doc, instance_id), id)
}

/// Whether a physical half stores its own copy of a feature.
///
/// A `Linked` feature is owned by the pair, so neither half may store a second
/// writable copy that could drift from the authored value.
fn stores_mount(doc: &ProjectDoc, instance_id: &str, id: &str) -> bool {
    stored_instance(doc, instance_id)
        .mounts
        .iter()
        .any(|mount| mount.id == id)
}

pub(super) fn linked_document() -> ProjectDoc {
    let mut doc = mirror_document();
    apply_change(&mut doc, link_pair_change("pair-left-right", "left")).unwrap();
    doc
}

#[test]
fn linking_a_pair_shares_construction_and_sets_both_ownerships() {
    let mut doc = mirror_document();
    let changed = apply_change(&mut doc, link_pair_change("pair-left-right", "left")).unwrap();
    assert_eq!(changed, vec!["pair-left-right", "left", "right"]);
    let pair = &pairs(&doc)[0];
    assert_eq!(pair.members, ["left".to_string(), "right".to_string()]);
    // The source's shared construction excludes its board-local mounts.
    assert_eq!(
        pair.construction,
        features::pair_construction(&edit_configuration())
    );
    assert_eq!(pair.features.len(), 1);
    assert_eq!(pair.features[0].author, "left");
    assert_eq!(
        features::member_state(pair, "left", "mount-1"),
        Some(MechanicalFeatureState::Linked)
    );
    assert_eq!(
        features::member_state(pair, "right", "mount-1"),
        Some(MechanicalFeatureState::Linked)
    );
    assert_eq!(
        ownership(&doc, "left"),
        MechanicalConstructionOwnership::Pair
    );
    assert_eq!(
        ownership(&doc, "right"),
        MechanicalConstructionOwnership::Pair
    );
    // The pair owns the single authored value. Both halves read it - the author
    // its stored value and the other half the reflected counterpart - and neither
    // keeps a second writable copy.
    assert_point(
        visible_mount(&doc, "left", "mount-1"),
        Vec2 { x: 2.0, y: 3.0 },
    );
    assert_point(
        visible_mount(&doc, "right", "mount-1"),
        Vec2 { x: -2.0, y: 3.0 },
    );
    assert!(!stores_mount(&doc, "left", "mount-1"));
    assert!(!stores_mount(&doc, "right", "mount-1"));
}

#[test]
fn linking_an_already_paired_instance_errors_and_mutates_nothing() {
    let mut doc = linked_document();
    let before = doc.clone();
    let error = apply_change(&mut doc, link_pair_change("pair-second", "left")).unwrap_err();
    assert!(
        error.contains("already belongs to a mechanical pair"),
        "{error}"
    );
    assert_eq!(doc, before);
}

#[test]
fn unlinking_keeps_geometry_and_localizes_ownership() {
    let mut doc = linked_document();
    // A pair-shared construction edit, as a linked settings change produces.
    doc.hardware.as_mut().unwrap().pairs[0]
        .construction
        .plate_thickness = 2.5;
    let before_right = visible_mount(&doc, "right", "mount-1");
    let before_left = visible_mount(&doc, "left", "mount-1");
    let changed = apply_instance(
        &mut doc,
        MechanicalChange::Pair(PairChange::Unlink {
            instance_id: "right".into(),
        }),
    )
    .unwrap();
    assert_eq!(changed, vec!["pair-left-right", "left", "right"]);
    assert!(pairs(&doc).is_empty());
    assert_eq!(
        ownership(&doc, "left"),
        MechanicalConstructionOwnership::Local
    );
    assert_eq!(
        ownership(&doc, "right"),
        MechanicalConstructionOwnership::Local
    );
    // The pair construction is materialized, and neither mount moved.
    assert_eq!(stored_instance(&doc, "left").plate_thickness, 2.5);
    assert_eq!(stored_instance(&doc, "right").plate_thickness, 2.5);
    assert_point(
        mount_at(stored_instance(&doc, "right"), "mount-1"),
        before_right,
    );
    assert_point(
        mount_at(stored_instance(&doc, "left"), "mount-1"),
        before_left,
    );
}

#[test]
fn make_local_and_omit_keep_the_other_half_linked_and_move_authorship_off_the_actor() {
    // The identity map reflects X, so each half shows the other's geometry mirrored.
    let shown = |id: &str| {
        if id == "left" {
            Vec2 { x: 2.0, y: 3.0 }
        } else {
            Vec2 { x: -2.0, y: 3.0 }
        }
    };
    for (omit, actor) in [
        (false, "right"),
        (false, "left"),
        (true, "right"),
        (true, "left"),
    ] {
        let other = if actor == "left" { "right" } else { "left" };
        let mut doc = linked_document();
        let (feature_id, instance_id) = ("mount-1".to_string(), actor.to_string());
        let change = if omit {
            MechanicalChange::Pair(PairChange::OmitFeatureMember {
                feature_id,
                instance_id,
            })
        } else {
            MechanicalChange::Pair(PairChange::MakeFeatureLocal {
                feature_id,
                instance_id,
            })
        };
        let label = format!("{change:?}");
        let changed = apply_instance(&mut doc, change).unwrap();
        // The pair and both member instances are affected, not just the edited half.
        assert_eq!(
            changed,
            vec!["mount-1", actor, "pair-left-right", other],
            "{label}"
        );
        let pair = &pairs(&doc)[0];
        let (acted_state, expected_author) = if omit {
            (MechanicalFeatureState::Omitted, other)
        } else if actor == "left" {
            (MechanicalFeatureState::Local, other)
        } else {
            (MechanicalFeatureState::Local, "left")
        };
        assert_eq!(
            features::member_state(pair, actor, "mount-1"),
            Some(acted_state),
            "{label}"
        );
        assert_eq!(
            features::member_state(pair, other, "mount-1"),
            Some(MechanicalFeatureState::Linked),
            "{label}"
        );
        // Authorship leaves an actor that no longer shares the value, and the
        // stored value stays in the author's frame.
        assert_eq!(pair.features[0].author, expected_author, "{label}");
        let MechanicalFeatureValue::Mount { mount } = &pair.features[0].value else {
            panic!("a linked mount stores a mount");
        };
        assert_point(mount.at, shown(expected_author));
        features::validate(&doc).unwrap();
        // The surviving linked half keeps the geometry it showed, derived from
        // the pair rather than stored on the half.
        assert_point(visible_mount(&doc, other, "mount-1"), shown(other));
        assert!(!stores_mount(&doc, other, "mount-1"), "{label}");
        if omit {
            assert!(stored_instance(&doc, actor).mounts.is_empty(), "{label}");
            assert!(
                !instance_config(&doc, actor)
                    .mounts
                    .iter()
                    .any(|mount| mount.id == "mount-1"),
                "an omitted half shows no linked geometry"
            );
        } else {
            // The localized half materializes the geometry it showed.
            assert_point(
                mount_at(stored_instance(&doc, actor), "mount-1"),
                shown(actor),
            );
        }
    }
}

#[test]
fn rejoin_restores_the_link_and_repeating_a_lifecycle_action_is_a_no_op() {
    let mut doc = linked_document();
    apply_instance(
        &mut doc,
        MechanicalChange::Pair(PairChange::MakeFeatureLocal {
            feature_id: "mount-1".into(),
            instance_id: "right".into(),
        }),
    )
    .unwrap();
    // The localized half has drifted to its own authored position.
    doc.hardware
        .as_mut()
        .unwrap()
        .instances
        .iter_mut()
        .find(|instance| instance.id == "right")
        .unwrap()
        .mechanical
        .as_mut()
        .unwrap()
        .mounts[0]
        .at = Vec2 { x: 100.0, y: 100.0 };

    let rejoin = MechanicalChange::Pair(PairChange::RejoinFeatureMember {
        feature_id: "mount-1".into(),
        instance_id: "right".into(),
        source_instance_id: "left".into(),
    });
    let changed = apply_instance(&mut doc, rejoin.clone()).unwrap();
    assert_eq!(changed, vec!["mount-1", "right", "left", "pair-left-right"]);
    let pair = &pairs(&doc)[0];
    assert_eq!(pair.features[0].author, "left");
    let MechanicalFeatureValue::Mount { mount } = &pair.features[0].value else {
        panic!("a linked mount stores a mount");
    };
    assert_point(mount.at, Vec2 { x: 2.0, y: 3.0 });
    assert_eq!(
        features::member_state(pair, "right", "mount-1"),
        Some(MechanicalFeatureState::Linked)
    );
    // The reflected counterpart replaced the drifted local geometry, and the
    // rejoined half derives it from the pair instead of storing a copy.
    assert_point(
        visible_mount(&doc, "right", "mount-1"),
        Vec2 { x: -2.0, y: 3.0 },
    );
    assert!(!stores_mount(&doc, "right", "mount-1"));

    // Repeating a lifecycle action that already holds is a no-op.
    let before = doc.clone();
    assert!(
        apply_instance(&mut doc, rejoin).unwrap().is_empty(),
        "an already linked half is unchanged"
    );
    assert_eq!(doc, before);
    doc.hardware.as_mut().unwrap().pairs[0].features[0].members[1].state =
        MechanicalFeatureState::Omitted;
    assert!(
        apply_instance(
            &mut doc,
            MechanicalChange::Pair(PairChange::OmitFeatureMember {
                feature_id: "mount-1".into(),
                instance_id: "right".into(),
            }),
        )
        .unwrap()
        .is_empty(),
        "an already omitted half is unchanged"
    );
}

#[test]
fn unknown_pair_feature_and_instance_ids_error_and_mutate_nothing() {
    let mut doc = linked_document();
    assert_rejected_unchanged(
        &mut doc,
        instance_target(),
        true,
        [
            MechanicalChange::Pair(PairChange::Unlink {
                instance_id: "ghost".into(),
            }),
            MechanicalChange::Pair(PairChange::MakeFeatureLocal {
                feature_id: "ghost".into(),
                instance_id: "right".into(),
            }),
            MechanicalChange::Pair(PairChange::OmitFeatureMember {
                feature_id: "mount-1".into(),
                instance_id: "ghost".into(),
            }),
            MechanicalChange::Pair(PairChange::RejoinFeatureMember {
                feature_id: "mount-1".into(),
                instance_id: "ghost".into(),
                source_instance_id: "left".into(),
            }),
        ],
    );
    let before = doc.clone();
    assert!(
        apply_plain(
            &mut doc,
            board_target(),
            link_pair_change("pair-left-right", "left")
        )
        .is_err(),
        "the projection template is required"
    );
    assert_eq!(doc, before);
}

#[test]
fn one_invalid_saved_opening_can_be_repaired_while_another_remains_invalid() {
    let mut doc = document();
    let mut first = opening("opening-1");
    first.height = 0.0;
    let mut second = opening("opening-2");
    second.height = -1.0;
    doc.mechanical.as_mut().unwrap().openings = Some(vec![first.clone(), second.clone()]);

    let changed = apply_change(
        &mut doc,
        MechanicalChange::Opening(OpeningChange::SetHeight {
            opening_id: first.id.clone(),
            height: 3.5,
        }),
    )
    .unwrap();

    assert!(changed.contains(&first.id));
    assert!(!changed.contains(&second.id));
    first.height = 3.5;
    assert_eq!(stored(&doc).openings.as_deref().unwrap(), [first, second]);
}

#[test]
fn material_selection_activates_profiles_and_method_changes_reconcile_them() {
    let mut doc = document_with_outline();
    let part_id = "bottom".to_owned();
    apply_change(
        &mut doc,
        MechanicalChange::Process(ProcessChange::AddOverride {
            part_id: part_id.clone(),
        }),
    )
    .unwrap();
    let bottom = |doc: &ProjectDoc| {
        stored(doc)
            .part_processes
            .as_ref()
            .unwrap()
            .iter()
            .find(|process| process.part_id == "bottom")
            .unwrap()
            .clone()
    };
    use crate::mechanical::dfm::{JLC_VERSION, LEGACY_VERSION};
    assert_eq!(bottom(&doc).constraints_version, LEGACY_VERSION);
    for (change, expected_profile, expected_material, expected_version) in [
        (
            MechanicalChange::Process(ProcessChange::SetMaterial {
                part_id: part_id.clone(),
                material: "SLA resin".into(),
            }),
            ManufacturingProcessProfile::Jlc3dpSla,
            None,
            JLC_VERSION,
        ),
        (
            MechanicalChange::Process(ProcessChange::SetMethod {
                part_id: part_id.clone(),
                method: PlateMethod::Cnc,
            }),
            ManufacturingProcessProfile::JlcCncMetal,
            Some("Aluminium"),
            JLC_VERSION,
        ),
        (
            MechanicalChange::Process(ProcessChange::SetMaterial {
                part_id,
                material: "Acrylic".into(),
            }),
            ManufacturingProcessProfile::JlcCncPlastic,
            None,
            JLC_VERSION,
        ),
    ] {
        apply_change(&mut doc, change).unwrap();
        let entry = bottom(&doc);
        assert_eq!(entry.profile, Some(expected_profile));
        assert_eq!(entry.constraints_version, expected_version);
        if let Some(material) = expected_material {
            assert_eq!(entry.material, material);
        }
    }
}

#[test]
fn manufacturing_presets_atomically_choose_method_material_and_jlc_rules() {
    use crate::model::ManufacturingProcessProfile as Profile;
    let mut doc = document();
    doc.mechanical = None;
    for profile in Profile::ALL {
        assert!(profile.material_options().iter().all(|material| {
            Profile::from_material(&profile.method(), material) == Some(profile)
        }));
        apply_plain(
            &mut doc,
            board_target(),
            MechanicalChange::Process(ProcessChange::SetPreset {
                part_id: "plate".into(),
                profile,
            }),
        )
        .unwrap();
        let config = stored(&doc);
        let process = config
            .part_processes
            .as_ref()
            .unwrap()
            .iter()
            .find(|process| process.part_id == "plate")
            .unwrap();
        assert_eq!(config.method, profile.method());
        assert_eq!(process.method, profile.method());
        assert_eq!(process.profile, Some(profile));
        assert!(
            profile
                .material_options()
                .contains(&process.material.as_str())
        );
        assert_eq!(
            process.constraints_version,
            crate::mechanical::dfm::JLC_VERSION
        );
        assert!(config.closure_mounts.is_none());
        assert_eq!(
            config
                .part_processes
                .as_ref()
                .unwrap()
                .iter()
                .find(|process| process.part_id == "bottom")
                .unwrap()
                .profile,
            Some(Profile::Jlc3dpFdm)
        );
    }
}

#[test]
fn process_overrides_admit_retainer_and_middle_frame_and_reject_electrical_parts() {
    let mut doc = document_with_outline();
    doc.parts.push(part_at("sw-1", "switch", 0., 0.));

    for part_id in ["top-case", "middle-frame"] {
        apply_change(
            &mut doc,
            MechanicalChange::Process(ProcessChange::SetPreset {
                part_id: part_id.into(),
                profile: ManufacturingProcessProfile::JlcCncMetal,
            }),
        )
        .unwrap();
        let process = stored(&doc)
            .part_processes
            .as_ref()
            .unwrap()
            .iter()
            .find(|entry| entry.part_id == part_id)
            .unwrap();
        assert_eq!(
            process.profile,
            Some(ManufacturingProcessProfile::JlcCncMetal)
        );
        assert_eq!(process.method, PlateMethod::Cnc);
        assert!(
            apply_change(
                &mut doc,
                MechanicalChange::Process(ProcessChange::SetThickness {
                    part_id: part_id.into(),
                    thickness: 4.0,
                }),
            )
            .is_err(),
            "derived-height targets reject independent thickness edits"
        );
    }

    assert!(
        apply_change(
            &mut doc,
            MechanicalChange::Process(ProcessChange::AddOverride {
                part_id: "sw-1".into(),
            }),
        )
        .is_err(),
        "electrical PCB components are not Case process targets"
    );
    assert!(
        apply_change(
            &mut doc,
            MechanicalChange::Process(ProcessChange::SetPreset {
                part_id: "sw-1".into(),
                profile: ManufacturingProcessProfile::Jlc3dpFdm,
            }),
        )
        .is_err()
    );
}

#[test]
fn auto_port_preferences_stay_local_on_a_mirrored_pair() {
    let mut doc = linked_document();
    doc.parts.push(part_at("usb", "nano", 0., 0.));
    doc.definitions.push(definition(
        "nano",
        "controller",
        Some(("ceoloide/mcu_nice_nano", json!({}))),
    ));
    doc.boards[0].part_ids.push("usb".into());
    let pair = doc.hardware.as_ref().unwrap().pairs[0].clone();
    let right = stored_instance(&doc, "right").clone();
    let changed = apply_plain(
        &mut doc,
        instance_target(),
        MechanicalChange::PartMounting(PartMountingChange::SetAutoPortEnabled {
            part_id: "usb".into(),
            enabled: false,
        }),
    )
    .unwrap();
    assert_eq!(changed, ["left"]);
    assert_eq!(stored_instance(&doc, "left").disabled_auto_ports, ["usb"]);
    assert_eq!(stored_instance(&doc, "right"), &right);
    assert_eq!(doc.hardware.as_ref().unwrap().pairs[0], pair);
}

#[test]
fn initializes_pcb_holes_for_automatic_closure_and_suspension_bosses() {
    use crate::mechanical::{inputs::effective_document, resolve};
    let mut doc = document_with_outline();
    doc.mechanical = None;
    doc.parts.push(part_at("key", "mx", 0., 0.));
    doc.boards[0].part_ids.push("key".into());
    doc.definitions
        .push(generator_definition("mx", "ceoloide/switch_mx", json!({})));
    let (effective, contours) = effective_document(&doc, &board_target()).unwrap();
    let automatic = resolve(&effective, &contours);
    assert!(!automatic.generation_blocked, "{:?}", automatic.diagnostics);
    assert!(automatic.closure_holes_blocking_fabrication());
    assert!(automatic.suggested_mounts.is_empty());
    assert!(!automatic.suggested_suspension_mounts.is_empty());

    apply_change(&mut doc, MechanicalChange::InitializeClosures).unwrap();
    let (effective, contours) = effective_document(&doc, &board_target()).unwrap();
    let accepted = resolve(&effective, &contours);
    assert!(!accepted.generation_blocked, "{:?}", accepted.diagnostics);
    assert!(!accepted.closure_holes_blocking_fabrication());
    assert_eq!(stored(&doc).mounts, automatic.suggested_suspension_mounts);
    let closures = automatic.suggested_mounts.iter().map(|closure| {
        let boss = &closure.mount;
        (
            boss,
            boss.boss_diameter.unwrap() + 2. * stored(&doc).clearance,
        )
    });
    let tray_supports = automatic
        .suggested_suspension_mounts
        .iter()
        .map(|boss| (boss, boss.hole_diameter));
    for (boss, diameter) in closures.chain(tray_supports) {
        let part = doc
            .parts
            .iter()
            .find(|part| part.pose.at == boss.at)
            .unwrap();
        assert!(doc.boards[0].part_ids.contains(&part.id));
        let definition = doc
            .definitions
            .iter()
            .find(|def| def.id == part.definition_id)
            .unwrap();
        assert_eq!(
            definition.generator.as_ref().unwrap().source,
            "ceoloide/mounting_hole_npth"
        );
        assert!(
            definition
                .pads
                .iter()
                .any(|pad| pad.drill == Some(diameter))
        );
    }

    // Missing persisted parts on an already-authored configuration take the same repair path.
    doc.parts
        .retain(|part| !part.id.starts_with("case-closure/"));
    let (effective, contours) = effective_document(&doc, &board_target()).unwrap();
    assert!(resolve(&effective, &contours).closure_holes_blocking_fabrication());
    apply_change(&mut doc, MechanicalChange::InitializeClosures).unwrap();
    let (effective, contours) = effective_document(&doc, &board_target()).unwrap();
    assert!(!resolve(&effective, &contours).closure_holes_blocking_fabrication());
}

#[test]
fn ordinary_first_edit_on_auto_tray_preserves_suggested_suspension_mounts() {
    use crate::mechanical::{inputs::effective_document, resolve};
    let mut doc = document_with_outline();
    doc.mechanical = None;
    doc.parts.push(part_at("key", "mx", 0., 0.));
    doc.boards[0].part_ids.push("key".into());
    doc.definitions
        .push(generator_definition("mx", "ceoloide/switch_mx", json!({})));
    let (effective, contours) = effective_document(&doc, &board_target()).unwrap();
    let automatic = resolve(&effective, &contours);
    assert!(!automatic.suggested_suspension_mounts.is_empty());

    apply_plain(
        &mut doc,
        board_target(),
        MechanicalChange::SetDimension {
            field: MechanicalDimension::WallThickness,
            value: 3.0,
        },
    )
    .unwrap();
    assert_eq!(
        stored(&doc).mounts.len(),
        automatic.suggested_suspension_mounts.len()
    );
    let (effective, contours) = effective_document(&doc, &board_target()).unwrap();
    let edited = resolve(&effective, &contours);
    assert!(edited.closure_holes_blocking_fabrication());
    let prepared = prepare_body(body(&edited, "bottom"));
    let details = BodyDetails::new(&prepared);
    for expected in &stored(&doc).mounts {
        assert!(
            details
                .regions
                .iter()
                .flat_map(|region| &region.mounts)
                .any(|mount| mount.boss.is_some() && mount.at == expected.at),
            "missing tray standoff at {:?} after ordinary first edit",
            expected.at
        );
    }
}

#[test]
fn scoped_enclosure_ir_changes_validate_persist_and_share_across_pairs() {
    let mut doc = linked_document();
    let arch = EnclosureArchitecture::Sandwich {
        layers: vec![
            StackLayerSpec {
                id: "bottom-layer".into(),
                name: "Bottom".into(),
                kind: StackLayerKind::ClosedPlate,
                thickness: 3.0,
                inset: None,
            },
            StackLayerSpec {
                id: "mid-layer".into(),
                name: "Mid frame".into(),
                kind: StackLayerKind::OpenMidFrame,
                thickness: 5.0,
                inset: Some(2.0),
            },
        ],
    };
    let attachments = ModularAttachments {
        weights: vec![WeightBaySpec {
            id: "main-weight".into(),
            name: "Main weight".into(),
            exposed: true,
            width: 60.0,
            depth: 25.0,
            thickness: 3.5,
            offset: Vec2 { x: 0.0, y: 0.0 },
        }],
        ..ModularAttachments::default()
    };
    let profile = ExteriorProfileSpec {
        typing_angle_deg: 6.0,
        tenting_angle_deg: 0.0,
        front_chin_height_mm: Some(17.5),
        top_chamfer_mm: 0.8,
        bottom_chamfer_mm: 1.2,
        cherry_lip: Some(CherryLipSpec {
            height_mm: 4.0,
            depth_mm: 3.0,
            angle_deg: 30.0,
        }),
        max_height_mm: None,
    };

    for change in [
        MechanicalChange::SetArchitecture(arch.clone()),
        MechanicalChange::SetAttachments(attachments.clone()),
        MechanicalChange::SetExteriorProfile(profile.clone()),
    ] {
        apply_plain(&mut doc, instance_target(), change).unwrap();
    }

    let pair_construction = &doc.hardware.as_ref().unwrap().pairs[0].construction;
    assert_eq!(pair_construction.architecture, arch);
    assert_eq!(pair_construction.attachments, attachments);
    assert_eq!(pair_construction.exterior_profile, profile);

    let right_config = instance_config(&doc, "right");
    assert_eq!(right_config.architecture, arch);
    assert_eq!(right_config.attachments, attachments);
    assert_eq!(right_config.exterior_profile, profile);

    // Invalid payloads are rejected without mutating the document.
    assert_rejected_unchanged(
        &mut doc,
        instance_target(),
        false,
        [
            MechanicalChange::SetArchitecture(EnclosureArchitecture::Sandwich { layers: vec![] }),
            MechanicalChange::SetExteriorProfile(ExteriorProfileSpec {
                typing_angle_deg: 45.0,
                ..ExteriorProfileSpec::default()
            }),
            MechanicalChange::SetAttachments(ModularAttachments {
                weights: vec![WeightBaySpec {
                    id: "".into(),
                    name: "Bad".into(),
                    exposed: false,
                    width: 10.0,
                    depth: 10.0,
                    thickness: 2.0,
                    offset: Vec2::default(),
                }],
                ..ModularAttachments::default()
            }),
        ],
    );
}

#[test]
fn exterior_profile_accepts_in_range_tenting_angles_and_rejects_out_of_range() {
    let mut doc = document();
    for tenting in [10.0, -20.0, 20.0] {
        apply_change(
            &mut doc,
            MechanicalChange::SetExteriorProfile(ExteriorProfileSpec {
                tenting_angle_deg: tenting,
                ..ExteriorProfileSpec::default()
            }),
        )
        .unwrap();
        assert_eq!(stored(&doc).exterior_profile.tenting_angle_deg, tenting);
    }
    assert_rejected_unchanged(
        &mut doc,
        board_target(),
        true,
        [25.0, -25.0, f64::NAN].map(|tenting| {
            MechanicalChange::SetExteriorProfile(ExteriorProfileSpec {
                tenting_angle_deg: tenting,
                ..ExteriorProfileSpec::default()
            })
        }),
    );
}

#[test]
fn tray_profile_and_rim_height_commit_through_the_architecture() {
    let mut doc = document();
    let tray = |profile, rim_height_mm| EnclosureArchitecture::Tray {
        profile,
        rim_height_mm,
    };
    for architecture in [
        tray(TrayProfile::LowProfile, None),
        tray(TrayProfile::LowProfile, Some(4.5)),
        tray(TrayProfile::Recessed, None),
    ] {
        apply_change(
            &mut doc,
            MechanicalChange::SetArchitecture(architecture.clone()),
        )
        .unwrap();
        assert_eq!(stored(&doc).architecture, architecture);
    }
    // Non-positive and non-finite rim heights are rejected without mutation.
    assert_rejected_unchanged(
        &mut doc,
        board_target(),
        true,
        [0.0, -1.0, f64::NAN, f64::INFINITY]
            .into_iter()
            .map(|invalid| {
                MechanicalChange::SetArchitecture(tray(TrayProfile::Recessed, Some(invalid)))
            }),
    );
}

#[test]
fn switching_a_gasket_to_tray_resolves_a_monolithic_tray() {
    use crate::mechanical::{inputs::effective_document, resolve};
    let mut doc = document_with_outline();
    apply_change(
        &mut doc,
        MechanicalChange::SetArchitecture(EnclosureArchitecture::floating_pcb_gasket_default()),
    )
    .unwrap();
    assert!(stored(&doc).architecture.is_gasket());

    apply_change(
        &mut doc,
        MechanicalChange::SetArchitecture(EnclosureArchitecture::default()),
    )
    .unwrap();
    assert!(stored(&doc).architecture.is_tray());

    let (effective, contours) = effective_document(&doc, &board_target()).unwrap();
    let resolved = resolve(&effective, &contours);
    assert!(
        resolved.case.bodies.iter().all(|b| b.body.id != "top-case"),
        "switching to Tray must resolve as a monolithic tray, not a 2-piece gasket case"
    );
}

/// A configured board carrying an MCU, a display and a spare part.
fn mounting_document() -> ProjectDoc {
    let mut doc = switch_document(
        vec![
            part_at("mcu", "nano", 10.0, 10.0),
            part_at("display", "view", 10.0, 10.0),
            part_at("spare", "view", 30.0, 30.0),
        ],
        vec![
            generator_definition("nano", "ceoloide/mcu_nice_nano", json!({})),
            generator_definition("view", "ceoloide/display_nice_view", json!({})),
        ],
    );
    doc.mechanical = Some(edit_configuration());
    doc
}

fn part_socket(doc: &ProjectDoc, part_id: &str) -> Option<SocketKind> {
    doc.parts
        .iter()
        .find(|part| part.id == part_id)
        .and_then(|part| part.socket_kind())
}

fn part_stack(doc: &ProjectDoc, part_id: &str) -> Option<PartStackSpec> {
    doc.parts
        .iter()
        .find(|part| part.id == part_id)
        .and_then(|part| part.stacked_on())
}

fn set_socket(part_id: &str, socket: Option<SocketKind>) -> MechanicalChange {
    MechanicalChange::PartMounting(PartMountingChange::SetSocket {
        part_id: part_id.into(),
        socket,
    })
}

fn set_stacked_on(part_id: &str, stacked_on: Option<PartStackSpec>) -> MechanicalChange {
    MechanicalChange::PartMounting(PartMountingChange::SetStackedOn {
        part_id: part_id.into(),
        stacked_on,
    })
}

fn stack_spec(parent_part_id: &str, clearance_z_mm: f64) -> PartStackSpec {
    PartStackSpec {
        parent_part_id: parent_part_id.into(),
        clearance_z_mm,
    }
}

fn normalized_configuration(doc: &ProjectDoc) -> MechanicalConfiguration {
    let mut configuration = stored(doc).clone();
    // Effective-input synthesis normalizes absent stabilizers on every
    // persisted settings edit; the expectation carries the same normalization.
    configuration.stabilizers.get_or_insert_default();
    configuration
}

#[test]
fn part_socket_commits_and_clears_as_a_pure_part_property() {
    let mut doc = mounting_document();
    let configuration = normalized_configuration(&doc);
    for (socket, expected) in [
        (Some(SocketKind::MillMaxLow), Some(SocketKind::MillMaxLow)),
        (
            Some(SocketKind::Custom { height_mm: 3.5 }),
            Some(SocketKind::Custom { height_mm: 3.5 }),
        ),
        (Some(SocketKind::Direct), Some(SocketKind::Direct)),
        (None, None),
    ] {
        let changed = apply_change(&mut doc, set_socket("mcu", socket)).unwrap();
        assert_eq!(changed, vec!["board".to_string(), "mcu".to_string()]);
        assert_eq!(part_socket(&doc, "mcu"), expected);
        assert_eq!(*stored(&doc), configuration);
        // Re-committing the accepted value is a no-op that reports nothing.
        assert!(
            apply_change(&mut doc, set_socket("mcu", socket))
                .unwrap()
                .is_empty()
        );
    }
    assert_eq!(*stored(&doc), configuration);
    assert_non_projecting(&[
        set_socket("mcu", Some(SocketKind::MillMaxLow)),
        set_socket("mcu", None),
    ]);
}

#[test]
fn part_socket_rejects_invalid_values_and_missing_parts_without_mutation() {
    let mut doc = mounting_document();
    // A member the document no longer carries, and a carried part that is not
    // a board member, both fail the board-membership check.
    doc.boards[0].part_ids.push("stale".into());
    doc.parts.push(part_at("orphan", "view", 40.0, 40.0));
    assert_rejected_unchanged(
        &mut doc,
        board_target(),
        true,
        [
            set_socket(
                "mcu",
                Some(SocketKind::Custom {
                    height_mm: f64::NAN,
                }),
            ),
            set_socket("mcu", Some(SocketKind::Custom { height_mm: -1.0 })),
            set_socket("mcu", Some(SocketKind::Custom { height_mm: 31.0 })),
            set_socket("ghost", Some(SocketKind::MillMaxLow)),
            set_socket("stale", Some(SocketKind::MillMaxLow)),
            set_socket("orphan", Some(SocketKind::MillMaxLow)),
            set_socket("ghost", None),
        ],
    );
}

#[test]
fn part_socket_commits_paired_assembly_and_rejects_bad_presets() {
    // Wave 0: paired Assembly persists via the existing SetSocket path with
    // its seating datum; invalid presets fail safely without mutation.
    use crate::model::{McuPinPreset, PcbSocketPreset};
    let mut doc = mounting_document();
    let assembly = SocketKind::Assembly {
        pcb: PcbSocketPreset::MillMax315,
        mcu_pin: McuPinPreset::MachinedRoundPin,
    };
    let changed = apply_change(&mut doc, set_socket("mcu", Some(assembly))).unwrap();
    assert_eq!(changed, vec!["board".to_string(), "mcu".to_string()]);
    assert_eq!(part_socket(&doc, "mcu"), Some(assembly));
    assert_eq!(part_socket(&doc, "mcu").unwrap().standoff_height_mm(), 2.41);
    assert_rejected_unchanged(
        &mut doc,
        board_target(),
        true,
        [set_socket(
            "mcu",
            Some(SocketKind::Assembly {
                pcb: PcbSocketPreset::Custom {
                    housing_height_mm: 4.0,
                    seating_datum_mm: f64::INFINITY,
                },
                mcu_pin: McuPinPreset::BarePin,
            }),
        )],
    );
}

#[test]
fn part_stack_commits_chains_and_clears_as_a_pure_part_property() {
    let mut doc = mounting_document();
    let configuration = normalized_configuration(&doc);
    for (part_id, spec) in [
        ("display", stack_spec("mcu", 1.0)),
        ("spare", stack_spec("display", 0.5)),
    ] {
        let changed = apply_change(&mut doc, set_stacked_on(part_id, Some(spec.clone()))).unwrap();
        assert_eq!(changed, vec!["board".to_string(), part_id.to_string()]);
        assert_eq!(part_stack(&doc, part_id), Some(spec));
    }
    assert_eq!(*stored(&doc), configuration);
    // Re-committing the accepted value is a no-op that reports nothing.
    assert!(
        apply_change(
            &mut doc,
            set_stacked_on("display", Some(stack_spec("mcu", 1.0)))
        )
        .unwrap()
        .is_empty()
    );
    apply_change(&mut doc, set_stacked_on("display", None)).unwrap();
    assert_eq!(part_stack(&doc, "display"), None);
    assert_eq!(*stored(&doc), configuration);
    assert_non_projecting(&[
        set_stacked_on("display", Some(stack_spec("mcu", 1.0))),
        set_stacked_on("display", None),
    ]);
}

#[test]
fn part_stack_rejects_invalid_self_parent_and_cycles_without_mutation() {
    let mut doc = mounting_document();
    apply_change(
        &mut doc,
        set_stacked_on("display", Some(stack_spec("mcu", 1.0))),
    )
    .unwrap();
    apply_change(
        &mut doc,
        set_stacked_on("spare", Some(stack_spec("display", 0.5))),
    )
    .unwrap();
    assert_rejected_unchanged(
        &mut doc,
        board_target(),
        true,
        [
            // Self-stacking, missing parts and invalid specs fail validation.
            set_stacked_on("display", Some(stack_spec("display", 1.0))),
            set_stacked_on("display", Some(stack_spec("ghost", 1.0))),
            set_stacked_on("ghost", Some(stack_spec("mcu", 1.0))),
            set_stacked_on("ghost", None),
            set_stacked_on("display", Some(stack_spec("", 1.0))),
            set_stacked_on("display", Some(stack_spec("mcu", f64::NAN))),
            set_stacked_on("display", Some(stack_spec("mcu", -0.5))),
            // Closing a two-link or three-link loop is a mounting cycle.
            set_stacked_on("mcu", Some(stack_spec("display", 1.0))),
            set_stacked_on("mcu", Some(stack_spec("spare", 1.0))),
        ],
    );
}

// ---- magnetic rails ---------------------------------------------------------------------------

fn rail(id: &str, anchor: f64) -> crate::model::MagneticRailAnchor {
    crate::model::MagneticRailAnchor {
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

fn use_magnetic_rails(configuration: &mut MechanicalConfiguration) {
    let mut architecture = crate::model::EnclosureArchitecture::plate_tab_gasket_default();
    if let crate::model::EnclosureArchitecture::Gasket { closure, .. } = &mut architecture {
        *closure = crate::model::CaseClosureSpec::default_magnetic_rails();
    }
    configuration.architecture = architecture;
}

fn rails_of(configuration: &MechanicalConfiguration) -> Vec<crate::model::MagneticRailAnchor> {
    configuration.magnetic_rails.clone().unwrap_or_default()
}

#[test]
fn magnetic_rail_placement_pins_upserts_and_resets_to_the_planner() {
    let mut doc = document();
    use_magnetic_rails(doc.mechanical.as_mut().unwrap());
    let set = MechanicalChange::MagneticRail(MagneticRailChange::SetPlacement {
        rails: vec![rail("board:rail:0", 0.25), rail("board:rail:1", 0.5)],
    });
    assert!(requires_projection(&set) && affects_outline(&set));
    let changed = apply_change(&mut doc, set).unwrap();
    for id in ["board:rail:0", "board:rail:1"] {
        assert!(changed.iter().any(|changed| changed == id), "{changed:?}");
    }
    let rails = rails_of(stored(&doc));
    assert_eq!(rails.len(), 2);
    assert!(
        rails
            .iter()
            .all(|rail| rail.placement == Some(GasketPlacement::User)),
        "an authored rail is pinned"
    );

    // Re-placing one rail replaces it in place and keeps its sibling.
    let mut moved = rail("board:rail:0", 0.3);
    moved.length = Some(35.0);
    apply_change(
        &mut doc,
        MechanicalChange::MagneticRail(MagneticRailChange::SetPlacement { rails: vec![moved] }),
    )
    .unwrap();
    let rails = rails_of(stored(&doc));
    assert_eq!(rails.len(), 2);
    assert_eq!(rails[0].anchor, 0.3);
    assert_eq!(rails[0].length, Some(35.0));
    assert_eq!(rails[1].anchor, 0.5);

    let reset = MechanicalChange::MagneticRail(MagneticRailChange::Reset);
    assert!(requires_projection(&reset));
    let changed = apply_change(&mut doc, reset).unwrap();
    for id in ["board:rail:0", "board:rail:1"] {
        assert!(changed.iter().any(|changed| changed == id), "{changed:?}");
    }
    assert_eq!(stored(&doc).magnetic_rails, None);
}

#[test]
fn invalid_magnetic_rail_placements_error_and_mutate_nothing() {
    let invalid = |mutate: fn(&mut crate::model::MagneticRailAnchor)| {
        let mut anchor = rail("board:rail:0", 0.25);
        mutate(&mut anchor);
        MechanicalChange::MagneticRail(MagneticRailChange::SetPlacement {
            rails: vec![anchor],
        })
    };
    let mut doc = document();
    use_magnetic_rails(doc.mechanical.as_mut().unwrap());
    assert_rejected_unchanged(
        &mut doc,
        board_target(),
        true,
        [
            MechanicalChange::MagneticRail(MagneticRailChange::SetPlacement { rails: vec![] }),
            MechanicalChange::MagneticRail(MagneticRailChange::SetPlacement {
                rails: vec![rail("board:rail:0", 0.1), rail("board:rail:0", 0.2)],
            }),
            invalid(|rail| rail.id.clear()),
            invalid(|rail| rail.region_id.clear()),
            invalid(|rail| rail.outline_key.clear()),
            invalid(|rail| rail.anchor = 1.5),
            invalid(|rail| rail.anchor = f64::NAN),
            invalid(|rail| rail.length = Some(0.0)),
            invalid(|rail| rail.length = Some(f64::INFINITY)),
        ],
    );
    // A closure that is not magnetic rails has no rails to place or reset.
    let mut screws = document();
    assert_rejected_unchanged(
        &mut screws,
        board_target(),
        true,
        [
            MechanicalChange::MagneticRail(MagneticRailChange::SetPlacement {
                rails: vec![rail("board:rail:0", 0.25)],
            }),
            MechanicalChange::MagneticRail(MagneticRailChange::Reset),
        ],
    );
}

/// A linked pair whose shared construction uses magnetic rails, with one rail
/// authored on the left half (so it joins the pair as a linked feature).
fn linked_rail_document() -> ProjectDoc {
    let mut doc = mirror_document();
    for instance in &mut doc.hardware.as_mut().unwrap().instances {
        use_magnetic_rails(instance.mechanical.as_mut().unwrap());
    }
    apply_change(&mut doc, link_pair_change("pair-left-right", "left")).unwrap();
    apply_instance(
        &mut doc,
        MechanicalChange::MagneticRail(MagneticRailChange::SetPlacement {
            rails: vec![rail("board:rail:0", 0.25)],
        }),
    )
    .unwrap();
    doc
}

fn visible_rail(doc: &ProjectDoc, instance_id: &str) -> Option<crate::model::MagneticRailAnchor> {
    rails_of(&instance_config(doc, instance_id))
        .into_iter()
        .find(|rail| rail.id == "board:rail:0")
}

#[test]
fn a_rail_added_on_a_paired_half_joins_the_pair_and_both_halves_show_it() {
    let doc = linked_rail_document();
    let pair = &pairs(&doc)[0];
    let feature = pair
        .features
        .iter()
        .find(|feature| feature.id == "board:rail:0")
        .expect("the authored rail joins the pair");
    assert_eq!(feature.kind, MechanicalFeatureKind::MagneticRail);
    assert_eq!(feature.author, "left");
    for half in ["left", "right"] {
        assert_eq!(
            features::member_state(pair, half, "board:rail:0"),
            Some(MechanicalFeatureState::Linked)
        );
        // A linked rail is owned by the pair; neither half stores a copy.
        assert!(rails_of(stored_instance(&doc, half)).is_empty(), "{half}");
        let shown = visible_rail(&doc, half).expect("both halves show the rail");
        // The rail keeps its perimeter association, fraction, length and pin.
        assert_eq!(shown.anchor, 0.25);
        assert_eq!(shown.length, Some(20.0));
        assert_eq!(shown.outline_key, "outline-key");
        assert_eq!(shown.placement, Some(GasketPlacement::User));
    }
    features::validate(&doc).unwrap();
}

#[test]
fn linked_rail_make_local_omit_and_rejoin_follow_the_feature_lifecycle() {
    // Make local materializes the rail the half showed; the other half stays linked.
    let mut doc = linked_rail_document();
    apply_instance(
        &mut doc,
        MechanicalChange::Pair(PairChange::MakeFeatureLocal {
            feature_id: "board:rail:0".into(),
            instance_id: "right".into(),
        }),
    )
    .unwrap();
    let pair = &pairs(&doc)[0];
    assert_eq!(
        features::member_state(pair, "right", "board:rail:0"),
        Some(MechanicalFeatureState::Local)
    );
    assert_eq!(
        features::member_state(pair, "left", "board:rail:0"),
        Some(MechanicalFeatureState::Linked)
    );
    let local = rails_of(stored_instance(&doc, "right"));
    assert_eq!(local.len(), 1);
    assert_eq!(local[0].anchor, 0.25);
    features::validate(&doc).unwrap();

    // The local half drifts, then rejoins from the left half's value.
    doc.hardware
        .as_mut()
        .unwrap()
        .instances
        .iter_mut()
        .find(|instance| instance.id == "right")
        .unwrap()
        .mechanical
        .as_mut()
        .unwrap()
        .magnetic_rails
        .as_mut()
        .unwrap()[0]
        .anchor = 0.9;
    apply_instance(
        &mut doc,
        MechanicalChange::Pair(PairChange::RejoinFeatureMember {
            feature_id: "board:rail:0".into(),
            instance_id: "right".into(),
            source_instance_id: "left".into(),
        }),
    )
    .unwrap();
    let pair = &pairs(&doc)[0];
    assert_eq!(
        features::member_state(pair, "right", "board:rail:0"),
        Some(MechanicalFeatureState::Linked)
    );
    assert!(rails_of(stored_instance(&doc, "right")).is_empty());
    assert_eq!(visible_rail(&doc, "right").unwrap().anchor, 0.25);

    // Omit removes the rail from one half only.
    apply_instance(
        &mut doc,
        MechanicalChange::Pair(PairChange::OmitFeatureMember {
            feature_id: "board:rail:0".into(),
            instance_id: "right".into(),
        }),
    )
    .unwrap();
    assert!(visible_rail(&doc, "right").is_none());
    assert_eq!(visible_rail(&doc, "left").unwrap().anchor, 0.25);
    features::validate(&doc).unwrap();
}

#[test]
fn moving_a_linked_rail_updates_the_pair_value_and_reset_removes_it_from_both_halves() {
    let mut doc = linked_rail_document();
    apply_instance(
        &mut doc,
        MechanicalChange::MagneticRail(MagneticRailChange::SetPlacement {
            rails: vec![rail("board:rail:0", 0.4)],
        }),
    )
    .unwrap();
    let pair = &pairs(&doc)[0];
    let MechanicalFeatureValue::MagneticRail { rail: stored_rail } = &pair
        .features
        .iter()
        .find(|feature| feature.id == "board:rail:0")
        .unwrap()
        .value
    else {
        panic!("a linked rail stores a rail");
    };
    assert_eq!(stored_rail.anchor, 0.4);
    assert_eq!(visible_rail(&doc, "right").unwrap().anchor, 0.4);

    apply_instance(
        &mut doc,
        MechanicalChange::MagneticRail(MagneticRailChange::Reset),
    )
    .unwrap();
    assert!(
        !pairs(&doc)[0]
            .features
            .iter()
            .any(|feature| feature.kind == MechanicalFeatureKind::MagneticRail),
        "resetting a linked rail removes the relationship"
    );
    assert!(visible_rail(&doc, "left").is_none());
    assert!(visible_rail(&doc, "right").is_none());
}

#[test]
fn remove_magnetic_rail_placement_unpins_one_anchor_without_disturbing_siblings() {
    let mut doc = document();
    use_magnetic_rails(doc.mechanical.as_mut().unwrap());
    apply_change(
        &mut doc,
        MechanicalChange::MagneticRail(MagneticRailChange::SetPlacement {
            rails: vec![rail("board:rail:0", 0.25), rail("board:rail:1", 0.65)],
        }),
    )
    .unwrap();
    let changed = apply_change(
        &mut doc,
        MechanicalChange::MagneticRail(MagneticRailChange::Remove {
            rail_id: "board:rail:0".into(),
        }),
    )
    .unwrap();
    assert!(changed.contains(&"board:rail:0".to_string()));
    let rails = rails_of(stored(&doc));
    assert_eq!(rails.len(), 1);
    assert_eq!(rails[0].id, "board:rail:1");

    apply_change(
        &mut doc,
        MechanicalChange::MagneticRail(MagneticRailChange::Remove {
            rail_id: "board:rail:1".into(),
        }),
    )
    .unwrap();
    assert_eq!(stored(&doc).magnetic_rails, None);

    assert_rejected_unchanged(
        &mut doc,
        board_target(),
        true,
        [MechanicalChange::MagneticRail(MagneticRailChange::Remove {
            rail_id: "missing".into(),
        })],
    );
}

#[test]
fn closure_mount_pins_store_deduplicate_and_prune_on_mount_removal() {
    let mut doc = document();
    if let EnclosureArchitecture::Gasket { closure, .. } =
        &mut doc.mechanical.as_mut().unwrap().architecture
    {
        *closure = CaseClosureSpec::Magnets {
            diameter_mm: 3.0,
            depth_mm: 2.1,
            step_height_mm: 3.0,
            radial_clearance_mm: 0.2,
            min_per_half: 2,
        };
    }
    let kind = stored(&doc)
        .architecture
        .expected_closure_mount_kind()
        .expect("discrete closures");
    let closure = |id: &str, x: f64| ClosureMount::new(kind, mount(id, x, 2.0));
    apply_change(
        &mut doc,
        MechanicalChange::Mount(MountChange::SetClosureMounts(vec![
            closure("m1", 2.0),
            closure("m2", 10.0),
        ])),
    )
    .unwrap();
    apply_change(
        &mut doc,
        MechanicalChange::Mount(MountChange::SetClosurePins(vec![
            "m1".into(),
            "m2".into(),
            "m1".into(),
        ])),
    )
    .unwrap();
    assert_eq!(
        stored(&doc).pinned_closure_mount_ids,
        Some(vec!["m1".into(), "m2".into()])
    );
    assert_rejected_unchanged(
        &mut doc,
        board_target(),
        true,
        [MechanicalChange::Mount(MountChange::SetClosurePins(vec![
            "".into(),
        ]))],
    );

    apply_change(
        &mut doc,
        MechanicalChange::Mount(MountChange::SetClosureMounts(vec![closure("m1", 2.0)])),
    )
    .unwrap();
    assert_eq!(
        stored(&doc).pinned_closure_mount_ids,
        Some(vec!["m1".into()])
    );

    apply_change(
        &mut doc,
        MechanicalChange::Mount(MountChange::Remove {
            collection: MountCollection::Closure,
            mount_id: "m1".into(),
        }),
    )
    .unwrap();
    assert_eq!(stored(&doc).pinned_closure_mount_ids, Some(Vec::new()));
}

#[test]
fn asymmetric_split_pair_rail_lifecycle_materializes_destination_contour_anchors() {
    let setup = || -> (ProjectDoc, Vec<BoardContours>, String) {
        let (mut doc, left_contours) = crate::test_support::rectangle_gasket_fixture();
        doc.boards[0].id = "board-left".into();
        let mut right_board = doc.boards[0].clone();
        right_board.id = "board-right".into();
        right_board.part_ids.clear();
        doc.boards.push(right_board);
        // Right half has a distinct width/height contour so its region_id, outline_key, and
        // perimeter anchor differ from a literal mirror copy of left's anchor.
        let right_contours = vec![crate::test_support::rectangle(-130.0, 0.0, 0.0, 70.0)];
        let board_contours = vec![
            BoardContours {
                board_id: "board-left".into(),
                contours: left_contours.clone(),
            },
            BoardContours {
                board_id: "board-right".into(),
                contours: right_contours,
            },
        ];
        let mut left_cfg = doc.mechanical.take().unwrap();
        left_cfg.board_id = "board-left".into();
        use_magnetic_rails(&mut left_cfg);
        let left_resolved = crate::mechanical::resolve(&doc, &left_contours);
        let _ = left_resolved;
        let mut right_cfg = left_cfg.clone();
        right_cfg.board_id = "board-right".into();
        let mut left_inst = instance(
            "left",
            "board-left",
            MechanicalConstructionOwnership::Local,
            Some(left_cfg),
        );
        left_inst.half = "left".into();
        let mut right_inst = instance(
            "right",
            "board-right",
            MechanicalConstructionOwnership::Local,
            Some(right_cfg),
        );
        right_inst.half = "right".into();
        doc.hardware = Some(hardware(
            vec![left_inst, right_inst],
            HardwareTransport::None,
        ));
        apply(
            &mut doc,
            &board_contours,
            &MechanicalEdit {
                target: board_target_for("board-left"),
                change: MechanicalChange::Pair(PairChange::Link {
                    pair_id: "pair-split".into(),
                    members: ["left".into(), "right".into()],
                    mapping: pose(0.0, 0.0, 0.0),
                    construction_source: "left".into(),
                    correspondences: Vec::new(),
                }),
                mounting_hole: Some(Box::new(mounting_hole_template())),
            },
        )
        .unwrap();

        let (eff_left, left_c) = crate::mechanical::inputs::effective_document_with_contours(
            &doc,
            &MechanicalTarget::Instance {
                instance_id: "left".into(),
            },
            &board_contours,
        )
        .unwrap();
        let seed_left = crate::mechanical::resolve(&eff_left, &left_c)
            .magnetic_rails
            .into_iter()
            .find(|r| r.normal.y < -0.5)
            .expect("left bottom rail");
        apply(
            &mut doc,
            &board_contours,
            &MechanicalEdit {
                target: MechanicalTarget::Instance {
                    instance_id: "left".into(),
                },
                change: MechanicalChange::MagneticRail(MagneticRailChange::SetPlacement {
                    rails: vec![MagneticRailAnchor {
                        id: "rail:shared".into(),
                        region_id: seed_left.region_id,
                        outline_key: seed_left.outline_key.clone(),
                        anchor: seed_left.anchor,
                        length: Some(seed_left.length),
                        placement: Some(GasketPlacement::User),
                        unlinked: false,
                        suppressed: false,
                    }],
                }),
                mounting_hole: Some(Box::new(mounting_hole_template())),
            },
        )
        .unwrap();
        (doc, board_contours, seed_left.outline_key)
    };
    fn board_target_for(board_id: &str) -> MechanicalTarget {
        MechanicalTarget::Board {
            board_id: board_id.into(),
        }
    }

    // 1. MakeFeatureLocal on derived right half materializes right-contour anchor with fit_error == None.
    let (mut doc_local, board_contours, left_outline_key) = setup();
    apply(
        &mut doc_local,
        &board_contours,
        &MechanicalEdit {
            target: MechanicalTarget::Instance {
                instance_id: "right".into(),
            },
            change: MechanicalChange::Pair(PairChange::MakeFeatureLocal {
                feature_id: "rail:shared".into(),
                instance_id: "right".into(),
            }),
            mounting_hole: Some(Box::new(mounting_hole_template())),
        },
    )
    .unwrap();
    let local_right = rails_of(stored_instance(&doc_local, "right"));
    assert_eq!(local_right.len(), 1);
    assert_ne!(
        local_right[0].outline_key, left_outline_key,
        "local anchor must rewrite outline_key for destination right half"
    );
    let (eff_right, right_c) = crate::mechanical::inputs::effective_document_with_contours(
        &doc_local,
        &MechanicalTarget::Instance {
            instance_id: "right".into(),
        },
        &board_contours,
    )
    .unwrap();
    let resolved_right = crate::mechanical::resolve(&eff_right, &right_c);
    let resolved_rail = resolved_right
        .magnetic_rails
        .iter()
        .find(|r| r.id == "rail:shared")
        .expect("resolved local right rail");
    assert_eq!(resolved_rail.fit_error, None);
    assert_eq!(local_right[0].outline_key, resolved_rail.outline_key);

    // 2. OmitFeatureMember on author left transfers authorship to right in right's contour frame.
    let (mut doc_omit, board_contours, left_outline_key) = setup();
    apply(
        &mut doc_omit,
        &board_contours,
        &MechanicalEdit {
            target: MechanicalTarget::Instance {
                instance_id: "left".into(),
            },
            change: MechanicalChange::Pair(PairChange::OmitFeatureMember {
                feature_id: "rail:shared".into(),
                instance_id: "left".into(),
            }),
            mounting_hole: Some(Box::new(mounting_hole_template())),
        },
    )
    .unwrap();
    let feature = pairs(&doc_omit)[0]
        .features
        .iter()
        .find(|f| f.id == "rail:shared")
        .unwrap();
    assert_eq!(feature.author, "right");
    let MechanicalFeatureValue::MagneticRail { rail: transferred } = &feature.value else {
        panic!("expected rail value");
    };
    assert_ne!(transferred.outline_key, left_outline_key);
    let (eff_right, right_c) = crate::mechanical::inputs::effective_document_with_contours(
        &doc_omit,
        &MechanicalTarget::Instance {
            instance_id: "right".into(),
        },
        &board_contours,
    )
    .unwrap();
    let resolved_right = crate::mechanical::resolve(&eff_right, &right_c);
    assert_eq!(
        resolved_right
            .magnetic_rails
            .iter()
            .find(|r| r.id == "rail:shared")
            .unwrap()
            .fit_error,
        None
    );

    // 3. UnlinkMirrorPair materializes destination-local rail on right half with fit_error == None.
    let (mut doc_unlink, board_contours, left_outline_key) = setup();
    apply(
        &mut doc_unlink,
        &board_contours,
        &MechanicalEdit {
            target: MechanicalTarget::Instance {
                instance_id: "left".into(),
            },
            change: MechanicalChange::Pair(PairChange::Unlink {
                instance_id: "left".into(),
            }),
            mounting_hole: Some(Box::new(mounting_hole_template())),
        },
    )
    .unwrap();
    let unlinked_right = rails_of(stored_instance(&doc_unlink, "right"));
    assert_eq!(unlinked_right.len(), 1);
    assert_ne!(unlinked_right[0].outline_key, left_outline_key);
    let (eff_right, right_c) = crate::mechanical::inputs::effective_document_with_contours(
        &doc_unlink,
        &MechanicalTarget::Instance {
            instance_id: "right".into(),
        },
        &board_contours,
    )
    .unwrap();
    let resolved_right = crate::mechanical::resolve(&eff_right, &right_c);
    assert_eq!(
        resolved_right
            .magnetic_rails
            .iter()
            .find(|r| r.id == "rail:shared")
            .unwrap()
            .fit_error,
        None
    );
}

#[test]
fn initialize_closures_initializes_foreign_only_stale_list_on_rigid_stack() {
    let mut doc = document_with_outline();
    doc.mechanical.as_mut().unwrap().closure_mounts = Some(vec![ClosureMount::new(
        ClosureMountKind::Magnet,
        mount("magnet:outline-0:0", 10.0, 10.0),
    )]);
    let changed = apply_change(&mut doc, MechanicalChange::InitializeClosures).unwrap();
    assert_eq!(changed[0], "board");
    let saved = stored(&doc)
        .closure_mounts
        .clone()
        .expect("saved closure mounts");
    assert!(
        !saved.is_empty(),
        "Rigid initialization should persist auto closures"
    );
    assert!(
        saved
            .iter()
            .all(|m| m.mount.id.starts_with("auto-closure/")),
        "foreign magnet entry must be replaced by fresh auto-closure entries: {saved:?}"
    );
    assert!(
        doc.parts.iter().any(|part| part
            .id
            .starts_with(crate::mechanical::clearance::PART_PREFIX)),
        "expected generated PCB mounting holes after InitializeClosures"
    );
}

#[test]
fn initialize_closures_prunes_obsolete_pcb_drills_on_magnetic_gasket_stack() {
    let magnets = CaseClosureSpec::Magnets {
        diameter_mm: 3.0,
        depth_mm: 2.1,
        step_height_mm: 3.0,
        radial_clearance_mm: 0.15,
        min_per_half: 4,
    };
    for closure in [magnets, CaseClosureSpec::default_magnetic_rails()] {
        let mut doc = document_with_outline();
        apply_change(&mut doc, MechanicalChange::InitializeClosures).unwrap();
        assert!(
            doc.parts
                .iter()
                .any(|p| p.id.starts_with(crate::mechanical::clearance::PART_PREFIX))
        );

        let cfg = doc.mechanical.as_mut().unwrap();
        cfg.wall_thickness = 4.0;
        cfg.architecture = EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Pcb,
            plate_mode: PlateMode::Plated,
            compression: GasketCompressionSpec::poron_default(),
            closure,
            tuning: GasketTuningSpec::default(),
            pad: GasketPadSpec::default(),
            two_piece: None,
        };

        apply_change(&mut doc, MechanicalChange::InitializeClosures).unwrap();
        assert!(
            !doc.parts
                .iter()
                .any(|p| p.id.starts_with(crate::mechanical::clearance::PART_PREFIX)),
            "obsolete generated closure parts must be removed on magnetic gasket switch"
        );
        assert!(
            !doc.definitions.iter().any(|d| d
                .id
                .starts_with(crate::mechanical::clearance::DEFINITION_PREFIX)),
            "obsolete generated closure definitions must be removed"
        );
        assert!(
            apply_change(&mut doc, MechanicalChange::InitializeClosures).is_err(),
            "follow-up InitializeClosures with no drift should reject cleanly"
        );
    }
}

fn assert_foreign_pair_initializes(
    left_closures: Option<Vec<ClosureMount>>,
    expected_prefix: &str,
    add_foreign_closure: impl FnOnce(&mut MechanicalMirrorPair),
) -> ProjectDoc {
    let mut doc = document_with_outline();
    let mut left_cfg = edit_configuration();
    left_cfg.mounts.clear();
    left_cfg.closure_mounts = left_closures;
    let mut right_cfg = edit_configuration();
    right_cfg.mounts.clear();
    right_cfg.closure_mounts = Some(Vec::new());
    let left_inst = instance(
        "left",
        "board",
        MechanicalConstructionOwnership::Pair,
        Some(left_cfg),
    );
    let mut right_inst = instance(
        "right",
        "board",
        MechanicalConstructionOwnership::Pair,
        Some(right_cfg),
    );
    right_inst.flipped = true;
    right_inst.half = "right".into();
    let mut pair = MechanicalMirrorPair {
        id: "pair-left-right".into(),
        members: ["left".into(), "right".into()],
        mapping: pose(0.0, 0.0, 0.0),
        construction: features::pair_construction(&edit_configuration()),
        construction_source: "left".into(),
        halves: None,
        features: Vec::new(),
    };
    add_foreign_closure(&mut pair);
    doc.hardware = Some(HardwareConfiguration {
        topology: HardwareTopology::Split,
        transport: HardwareTransport::None,
        boards: Vec::new(),
        instances: vec![left_inst, right_inst],
        pairs: vec![pair],
    });
    doc.mechanical = None;
    features::validate(&doc).expect("fixture pair should be valid");

    let right_target = MechanicalTarget::Instance {
        instance_id: "right".into(),
    };
    let left_target = MechanicalTarget::Instance {
        instance_id: "left".into(),
    };
    apply(
        &mut doc,
        &[],
        &MechanicalEdit {
            target: right_target.clone(),
            change: MechanicalChange::InitializeClosures,
            mounting_hole: Some(Box::new(mounting_hole_template())),
        },
    )
    .unwrap();
    features::validate(&doc).expect("initialized pair should remain valid");

    let pair = &pairs(&doc)[0];
    for half in ["left", "right"] {
        let config = instance_config(&doc, half);
        let mut linked_ids: Vec<&str> = pair
            .features
            .iter()
            .filter(|f| {
                matches!(
                    &f.value,
                    MechanicalFeatureValue::ClosureMount { closure }
                        if Some(closure.kind) == config.architecture.expected_closure_mount_kind()
                )
            })
            .filter_map(|f| {
                f.members.iter().find(|member| {
                    member.instance_id == half && member.state == MechanicalFeatureState::Linked
                })
            })
            .map(|member| member.feature_id.as_str())
            .collect();
        assert!(
            !linked_ids.is_empty(),
            "{half}: expected active linked closures on pair: {:?}",
            pair.features
        );
        assert!(
            linked_ids.iter().all(|id| id.starts_with(expected_prefix)),
            "{half}: expected active linked closures starting with {expected_prefix:?}, got {linked_ids:?}"
        );
        linked_ids.sort_unstable();
        let effective = config
            .effective_closure_mounts()
            .expect("effective closures should now be Some on paired half");
        let mut actual_ids: Vec<&str> = effective.iter().map(|m| m.mount.id.as_str()).collect();
        actual_ids.sort_unstable();
        assert_eq!(
            actual_ids, linked_ids,
            "{half}: effective closures should match linked proposals"
        );
    }
    assert!(
        doc.parts
            .iter()
            .any(|p| p.id.starts_with(crate::mechanical::clearance::PART_PREFIX)),
        "expected projected PCB closure holes after pair initialization"
    );
    for target in [left_target, right_target] {
        assert!(
            apply(
                &mut doc,
                &[],
                &MechanicalEdit {
                    target,
                    change: MechanicalChange::InitializeClosures,
                    mounting_hole: Some(Box::new(mounting_hole_template())),
                },
            )
            .is_err(),
            "follow-up InitializeClosures on paired half should reject once synced"
        );
    }
    doc
}

fn stale_closure_mount(id: &str) -> Mount {
    Mount {
        id: id.into(),
        at: Vec2 { x: 10.0, y: 10.0 },
        kind: MountKind::Hole,
        hole_diameter: 3.1,
        boss_diameter: Some(5.5),
        height: None,
    }
}

#[test]
fn initialize_closures_initializes_pair_with_foreign_only_linked_magnet_closure() {
    assert_foreign_pair_initializes(Some(Vec::new()), "auto-closure/", |pair| {
        let stale_magnet = stale_closure_mount("magnet:outline-0:0");
        features::add_linked_feature(
            pair,
            MechanicalFeature {
                id: stale_magnet.id.clone(),
                kind: MechanicalFeatureKind::ClosureMount,
                author: "left".into(),
                value: MechanicalFeatureValue::ClosureMount {
                    closure: ClosureMount::new(ClosureMountKind::Magnet, stale_magnet),
                },
                members: Vec::new(),
            },
        )
        .unwrap();
    });
}

#[test]
fn initialize_closures_initializes_pair_when_linked_member_ids_are_foreign_despite_screw_stored_id()
{
    assert_foreign_pair_initializes(Some(Vec::new()), "auto-closure/", |pair| {
        let stale_screw = stale_closure_mount("closure-legacy");
        pair.features.push(MechanicalFeature {
            id: stale_screw.id.clone(),
            kind: MechanicalFeatureKind::ClosureMount,
            author: "left".into(),
            value: MechanicalFeatureValue::ClosureMount {
                closure: ClosureMount::new(ClosureMountKind::Magnet, stale_screw),
            },
            members: vec![
                MechanicalFeatureMember {
                    instance_id: "left".into(),
                    feature_id: "magnet:outline-0:0".into(),
                    state: MechanicalFeatureState::Linked,
                },
                MechanicalFeatureMember {
                    instance_id: "right".into(),
                    feature_id: "magnet:outline-0:0".into(),
                    state: MechanicalFeatureState::Linked,
                },
            ],
        });
    });
}

fn stale_foreign_magnet_pair_feature(feature_id: &str, stored_mount_id: &str) -> MechanicalFeature {
    MechanicalFeature {
        id: feature_id.into(),
        kind: MechanicalFeatureKind::ClosureMount,
        author: "left".into(),
        value: MechanicalFeatureValue::ClosureMount {
            closure: ClosureMount::new(
                ClosureMountKind::Magnet,
                stale_closure_mount(stored_mount_id),
            ),
        },
        members: vec![
            MechanicalFeatureMember {
                instance_id: "left".into(),
                feature_id: "magnet:outline-0:0".into(),
                state: MechanicalFeatureState::Linked,
            },
            MechanicalFeatureMember {
                instance_id: "right".into(),
                feature_id: "magnet:outline-0:0".into(),
                state: MechanicalFeatureState::Linked,
            },
        ],
    }
}

fn probed_auto_closure_ids() -> Vec<String> {
    let mut probe = document_with_outline();
    probe.mechanical.as_mut().unwrap().mounts.clear();
    apply_change(&mut probe, MechanicalChange::InitializeClosures).unwrap();
    probe
        .mechanical
        .as_ref()
        .unwrap()
        .effective_closure_mounts()
        .unwrap()
        .into_iter()
        .map(|m| m.mount.id)
        .collect()
}

#[test]
fn initialize_closures_promotes_source_mount_colliding_with_stale_pair_feature_id() {
    let doc = assert_foreign_pair_initializes(
        Some(vec![ClosureMount::new(
            ClosureMountKind::Screw,
            stale_closure_mount("closure-legacy"),
        )]),
        "closure-legacy",
        |pair| {
            pair.features.push(stale_foreign_magnet_pair_feature(
                "closure-legacy",
                "closure-legacy",
            ));
        },
    );
    assert_eq!(
        instance_config(&doc, "left")
            .effective_closure_mounts()
            .unwrap()
            .iter()
            .map(|m| m.mount.id.as_str())
            .collect::<Vec<_>>(),
        vec!["closure-legacy_2"]
    );
}

#[test]
fn initialize_closures_promotes_bare_magnet_id_preserving_screw_classification() {
    let doc = assert_foreign_pair_initializes(
        Some(vec![ClosureMount::new(
            ClosureMountKind::Screw,
            stale_closure_mount("magnet"),
        )]),
        "magnet",
        |pair| {
            pair.features
                .push(stale_foreign_magnet_pair_feature("magnet", "magnet"));
        },
    );
    for half in ["left", "right"] {
        assert_eq!(
            instance_config(&doc, half)
                .effective_closure_mounts()
                .unwrap()
                .iter()
                .map(|m| m.mount.id.as_str())
                .collect::<Vec<_>>(),
            vec!["magnet_2"],
            "{half}: bare screw ID `magnet` must stay classified as screw after disambiguation"
        );
    }
}

#[test]
fn initialize_closures_promotes_source_mount_avoiding_local_member_id_reservation() {
    let doc = assert_foreign_pair_initializes(
        Some(vec![ClosureMount::new(
            ClosureMountKind::Screw,
            stale_closure_mount("closure-legacy"),
        )]),
        "closure-legacy",
        |pair| {
            pair.features.push(MechanicalFeature {
                id: "stale-magnet-feature".into(),
                kind: MechanicalFeatureKind::ClosureMount,
                author: "right".into(),
                value: MechanicalFeatureValue::ClosureMount {
                    closure: ClosureMount::new(
                        ClosureMountKind::Magnet,
                        stale_closure_mount("magnet:outline-0:0"),
                    ),
                },
                members: vec![
                    MechanicalFeatureMember {
                        instance_id: "left".into(),
                        feature_id: "closure-legacy".into(),
                        state: MechanicalFeatureState::Local,
                    },
                    MechanicalFeatureMember {
                        instance_id: "right".into(),
                        feature_id: "magnet:outline-0:0".into(),
                        state: MechanicalFeatureState::Linked,
                    },
                ],
            });
        },
    );
    assert_eq!(
        instance_config(&doc, "left")
            .effective_closure_mounts()
            .unwrap()
            .iter()
            .map(|m| m.mount.id.as_str())
            .collect::<Vec<_>>(),
        vec!["closure-legacy_2"]
    );
}

#[test]
fn initialize_closures_proposals_avoid_omitted_member_id_reservation() {
    let reserved_auto_id = probed_auto_closure_ids().into_iter().next().unwrap();
    let doc = assert_foreign_pair_initializes(None, "auto-closure/", |pair| {
        pair.features.push(MechanicalFeature {
            id: "stale-magnet-feature".into(),
            kind: MechanicalFeatureKind::ClosureMount,
            author: "right".into(),
            value: MechanicalFeatureValue::ClosureMount {
                closure: ClosureMount::new(
                    ClosureMountKind::Magnet,
                    stale_closure_mount("magnet:outline-0:0"),
                ),
            },
            members: vec![
                MechanicalFeatureMember {
                    instance_id: "left".into(),
                    feature_id: reserved_auto_id.clone(),
                    state: MechanicalFeatureState::Omitted,
                },
                MechanicalFeatureMember {
                    instance_id: "right".into(),
                    feature_id: "magnet:outline-0:0".into(),
                    state: MechanicalFeatureState::Linked,
                },
            ],
        });
    });
    let ids: Vec<String> = instance_config(&doc, "left")
        .effective_closure_mounts()
        .unwrap()
        .into_iter()
        .map(|m| m.mount.id)
        .collect();
    assert!(!ids.contains(&reserved_auto_id), "{ids:?}");
    assert!(ids.contains(&format!("{reserved_auto_id}_2")), "{ids:?}");
}

#[test]
fn initialize_closures_proposals_do_not_shadow_other_half_local_closures() {
    let suggested_ids = probed_auto_closure_ids();
    assert!(!suggested_ids.is_empty());
    let reserved_auto_id = suggested_ids[0].clone();
    let direct_local_id = suggested_ids.get(1).cloned();

    let renamed_local = Mount {
        id: format!("{reserved_auto_id}_2"),
        at: Vec2 { x: 25.0, y: 15.0 },
        kind: MountKind::Hole,
        hole_diameter: 3.1,
        boss_diameter: Some(5.5),
        height: None,
    };
    let mut local_right_mounts = vec![ClosureMount::new(
        ClosureMountKind::Screw,
        renamed_local.clone(),
    )];
    let direct_local = direct_local_id.as_ref().map(|second_id| Mount {
        id: second_id.clone(),
        at: Vec2 { x: -25.0, y: -15.0 },
        kind: MountKind::Hole,
        hole_diameter: 3.1,
        boss_diameter: Some(5.5),
        height: None,
    });
    if let Some(mount) = &direct_local {
        local_right_mounts.push(ClosureMount::new(ClosureMountKind::Screw, mount.clone()));
    }

    let mut doc = document_with_outline();
    let mut left_cfg = edit_configuration();
    left_cfg.mounts.clear();
    left_cfg.closure_mounts = None;
    let mut right_cfg = edit_configuration();
    right_cfg.mounts.clear();
    right_cfg.closure_mounts = Some(local_right_mounts.clone());
    let left_inst = instance(
        "left",
        "board",
        MechanicalConstructionOwnership::Pair,
        Some(left_cfg),
    );
    let mut right_inst = instance(
        "right",
        "board",
        MechanicalConstructionOwnership::Pair,
        Some(right_cfg),
    );
    right_inst.flipped = true;
    right_inst.half = "right".into();
    let pair = MechanicalMirrorPair {
        id: "pair-left-right".into(),
        members: ["left".into(), "right".into()],
        mapping: pose(0.0, 0.0, 0.0),
        construction: features::pair_construction(&edit_configuration()),
        construction_source: "left".into(),
        halves: None,
        features: vec![MechanicalFeature {
            id: "stale-magnet-feature".into(),
            kind: MechanicalFeatureKind::ClosureMount,
            author: "right".into(),
            value: MechanicalFeatureValue::ClosureMount {
                closure: ClosureMount::new(
                    ClosureMountKind::Magnet,
                    stale_closure_mount("magnet:outline-0:0"),
                ),
            },
            members: vec![
                MechanicalFeatureMember {
                    instance_id: "left".into(),
                    feature_id: reserved_auto_id.clone(),
                    state: MechanicalFeatureState::Omitted,
                },
                MechanicalFeatureMember {
                    instance_id: "right".into(),
                    feature_id: "magnet:outline-0:0".into(),
                    state: MechanicalFeatureState::Linked,
                },
            ],
        }],
    };
    doc.hardware = Some(HardwareConfiguration {
        topology: HardwareTopology::Split,
        transport: HardwareTransport::None,
        boards: Vec::new(),
        instances: vec![left_inst, right_inst],
        pairs: vec![pair],
    });
    doc.mechanical = None;
    features::validate(&doc).expect("fixture pair should be valid");

    let left_target = MechanicalTarget::Instance {
        instance_id: "left".into(),
    };
    let right_target = MechanicalTarget::Instance {
        instance_id: "right".into(),
    };
    apply(
        &mut doc,
        &[],
        &MechanicalEdit {
            target: left_target.clone(),
            change: MechanicalChange::InitializeClosures,
            mounting_hole: Some(Box::new(mounting_hole_template())),
        },
    )
    .unwrap();
    features::validate(&doc).expect("initialized pair should remain valid");

    let left_ids: Vec<String> = instance_config(&doc, "left")
        .effective_closure_mounts()
        .unwrap()
        .into_iter()
        .map(|m| m.mount.id)
        .collect();
    assert!(!left_ids.contains(&reserved_auto_id), "{left_ids:?}");
    assert!(
        !left_ids.contains(&format!("{reserved_auto_id}_2")),
        "{left_ids:?}"
    );
    assert!(
        left_ids.contains(&format!("{reserved_auto_id}_3")),
        "{left_ids:?}"
    );
    if let Some(second_id) = &direct_local_id {
        assert!(!left_ids.contains(second_id), "{left_ids:?}");
        assert!(left_ids.contains(&format!("{second_id}_2")), "{left_ids:?}");
    }

    let right_stored = doc
        .hardware
        .as_ref()
        .unwrap()
        .instances
        .iter()
        .find(|i| i.id == "right")
        .unwrap()
        .mechanical
        .as_ref()
        .unwrap()
        .closure_mounts
        .as_ref()
        .unwrap();
    assert_eq!(right_stored, &local_right_mounts);

    let right_effective = instance_config(&doc, "right")
        .effective_closure_mounts()
        .unwrap();
    assert_eq!(
        right_effective
            .iter()
            .find(|m| m.mount.id == renamed_local.id)
            .map(|m| m.mount.at),
        Some(renamed_local.at),
        "other half's local closure geometry must not be shadowed: {right_effective:?}"
    );
    if let Some(mount) = &direct_local {
        assert_eq!(
            right_effective
                .iter()
                .find(|m| m.mount.id == mount.id)
                .map(|m| m.mount.at),
            Some(mount.at),
            "other half's direct local closure geometry must not be shadowed: {right_effective:?}"
        );
    }
    assert!(
        right_effective
            .iter()
            .any(|m| m.mount.id == format!("{reserved_auto_id}_3")),
        "reflected linked proposal should still appear alongside right's local mounts: {right_effective:?}"
    );

    assert!(
        doc.parts
            .iter()
            .any(|p| p.id.starts_with(crate::mechanical::clearance::PART_PREFIX)),
        "expected projected PCB closure holes after pair initialization"
    );
    for target in [left_target, right_target] {
        assert!(
            apply(
                &mut doc,
                &[],
                &MechanicalEdit {
                    target,
                    change: MechanicalChange::InitializeClosures,
                    mounting_hole: Some(Box::new(mounting_hole_template())),
                },
            )
            .is_err(),
            "follow-up InitializeClosures on paired half should reject once synced"
        );
    }
}

#[test]
fn switching_from_gasket_to_top_mount_clears_stale_gasket_closures_and_outboard_gasket_emits_no_pcb_holes()
 {
    let mut doc = document_with_outline();
    apply_change(
        &mut doc,
        MechanicalChange::SetArchitecture(EnclosureArchitecture::floating_pcb_gasket_default()),
    )
    .unwrap();
    // Adopting closure positions works on a gasket architecture.
    let outboard_gasket_screw = Mount {
        id: "closure:outline-0:0".into(),
        at: Vec2 { x: 46.0, y: 0.0 },
        kind: MountKind::Boss,
        hole_diameter: 2.2,
        boss_diameter: Some(4.8),
        height: Some(8.0),
    };
    apply_change(
        &mut doc,
        MechanicalChange::Mount(MountChange::AdoptClosurePositions(vec![ClosureMount::new(
            ClosureMountKind::GasketScrew,
            outboard_gasket_screw.clone(),
        )])),
    )
    .unwrap();
    assert!(
        crate::mechanical::clearance::desired_board_holes(&doc, &[], "board").is_empty(),
        "outboard gasket closure screws must never project PCB mounting holes"
    );
    assert!(
        doc.parts.iter().all(|part| !part
            .id
            .starts_with(crate::mechanical::clearance::PART_PREFIX)),
        "projecting an outboard gasket screw must not create floating NPTH parts outside the PCB"
    );
    assert!(
        apply_change(
            &mut doc,
            MechanicalChange::Mount(MountChange::AddSuggestedClosures(vec![ClosureMount::new(
                ClosureMountKind::GasketScrew,
                outboard_gasket_screw.clone()
            )])),
        )
        .is_err(),
        "AddSuggestedClosures must reject Gasket mounts"
    );

    // Seed a custom suspension mount and a second gasket screw to verify
    // selective cleanup on switch.
    doc.mechanical.as_mut().unwrap().mounts.push(Mount {
        id: "custom-suspension".into(),
        at: Vec2 { x: 0.0, y: 0.0 },
        ..outboard_gasket_screw
    });
    doc.mechanical
        .as_mut()
        .unwrap()
        .closure_mounts
        .as_mut()
        .unwrap()
        .push(ClosureMount::new(
            ClosureMountKind::GasketScrew,
            Mount {
                id: "auto-closure/closure:outline-0:0".into(),
                at: Vec2 { x: -46.0, y: 0.0 },
                kind: MountKind::Boss,
                hole_diameter: 2.2,
                boss_diameter: Some(4.8),
                height: Some(8.0),
            },
        ));

    apply_change(
        &mut doc,
        MechanicalChange::SetArchitecture(EnclosureArchitecture::TopMount {
            two_piece: crate::model::TwoPieceSpec {
                bezel_top_height: 8.0,
                bezel_margin: 4.0,
                bezel_overhang: 0.0,
                parting_seam_z: None,
                lip: None,
                blocker: None,
                overlap: None,
            },
        }),
    )
    .unwrap();
    let cfg = stored(&doc);
    assert!(
        cfg.closure_mounts
            .iter()
            .flatten()
            .all(|m| m.kind == ClosureMountKind::Screw),
        "stale gasket closure mounts must be stripped on TopMount switch: {:?}",
        cfg.closure_mounts
    );
    assert_eq!(
        cfg.mounts.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["custom-suspension"]
    );
}

// ---- lane 1: gasket validation & fit attribution ----

fn support_anchor(
    id: &str,
    region_id: &str,
    outline_key: &str,
    anchor: f64,
    length: Option<f64>,
    width: Option<f64>,
) -> MechanicalGasketAnchor {
    MechanicalGasketAnchor {
        length,
        width,
        placement: None,
        id: id.into(),
        region_id: region_id.into(),
        outline_key: outline_key.into(),
        anchor,
        unlinked: false,
    }
}

fn gasket_document() -> ProjectDoc {
    let mut doc = document();
    let config = doc.mechanical.as_mut().unwrap();
    config.architecture = EnclosureArchitecture::plate_tab_gasket_default();
    doc
}

#[test]
fn gasket_support_placement_validates_associations_and_dimensions() {
    let valid = || support_anchor("board:0", "board", "key", 0.25, Some(20.0), Some(3.0));
    for (name, anchors, field) in [
        (
            "empty region",
            vec![support_anchor("board:0", "", "key", 0.25, None, None)],
            "region",
        ),
        (
            "blank region",
            vec![support_anchor("board:0", "   ", "key", 0.25, None, None)],
            "region",
        ),
        (
            "empty outline",
            vec![support_anchor("board:0", "board", "", 0.25, None, None)],
            "outline",
        ),
        (
            "zero length",
            vec![support_anchor(
                "board:0",
                "board",
                "key",
                0.25,
                Some(0.0),
                None,
            )],
            "length",
        ),
        (
            "negative length",
            vec![support_anchor(
                "board:0",
                "board",
                "key",
                0.25,
                Some(-1.0),
                None,
            )],
            "length",
        ),
        (
            "non-finite length",
            vec![support_anchor(
                "board:0",
                "board",
                "key",
                0.25,
                Some(f64::NAN),
                None,
            )],
            "length",
        ),
        (
            "narrow width",
            vec![support_anchor(
                "board:0",
                "board",
                "key",
                0.25,
                None,
                Some(0.2),
            )],
            "width",
        ),
        (
            "anchor range",
            vec![support_anchor("board:0", "board", "key", 1.5, None, None)],
            "anchor",
        ),
        ("duplicate", vec![valid(), valid()], "Duplicate"),
        (
            "empty peer id",
            vec![valid(), support_anchor("", "board", "key", 0.3, None, None)],
            "must not be empty",
        ),
    ] {
        let mut doc = gasket_document();
        let before = doc.clone();
        let error = apply_change(
            &mut doc,
            MechanicalChange::GasketSupport(GasketSupportChange::SetPlacement {
                support_id: "board:0".into(),
                anchors,
            }),
        )
        .expect_err(name);
        assert!(error.contains(field), "{name}: {error:?} names {field}");
        assert_eq!(doc, before, "{name} mutates nothing");
    }
    // A fully specified placement stores its resized dimensions.
    let mut doc = gasket_document();
    apply_change(
        &mut doc,
        MechanicalChange::GasketSupport(GasketSupportChange::SetPlacement {
            support_id: "board:0".into(),
            anchors: vec![valid()],
        }),
    )
    .unwrap();
    let anchors = &stored(&doc).gasket_supports;
    assert_eq!(anchors.len(), 1);
    assert_eq!(anchors[0].length, Some(20.0));
    assert_eq!(anchors[0].width, Some(3.0));
}

#[test]
fn gasket_support_placement_keeps_saved_non_standard_lengths() {
    for length in [12.0, 25.0] {
        let saved = || support_anchor("board:0", "board", "key", 0.25, Some(length), Some(3.0));
        let mut doc = gasket_document();
        let mut moved = saved();
        moved.anchor = 0.4;
        apply_change(
            &mut doc,
            MechanicalChange::GasketSupport(GasketSupportChange::SetPlacement {
                support_id: "board:0".into(),
                anchors: vec![moved],
            }),
        )
        .unwrap_or_else(|error| panic!("{length} mm position-only drag: {error}"));
        let anchors = &stored(&doc).gasket_supports;
        assert_eq!(anchors[0].anchor, 0.4);
        assert_eq!(anchors[0].length, Some(length), "the saved length survives");

        let before = doc.clone();
        let error = apply_change(
            &mut doc,
            MechanicalChange::GasketSupport(GasketSupportChange::SetLength {
                support_id: "board:0".into(),
                anchors: vec![saved()],
                value: length,
            }),
        )
        .expect_err("editing the length still requires a standard cut length");
        assert!(!error.is_empty());
        assert_eq!(doc, before);
    }
}

#[test]
fn magnetic_rail_placement_errors_name_the_rail_and_field() {
    let invalid = |mutate: fn(&mut crate::model::MagneticRailAnchor)| {
        let mut anchor = rail("board:rail:0", 0.25);
        mutate(&mut anchor);
        anchor
    };
    for (name, rails, field) in [
        (
            "empty",
            vec![],
            "At least one magnetic rail placement is required.",
        ),
        ("empty id", vec![invalid(|rail| rail.id.clear())], "rail id"),
        (
            "duplicate",
            vec![rail("board:rail:0", 0.1), rail("board:rail:0", 0.2)],
            "Duplicate",
        ),
        (
            "empty region",
            vec![invalid(|rail| rail.region_id.clear())],
            "region",
        ),
        (
            "empty outline",
            vec![invalid(|rail| rail.outline_key.clear())],
            "outline",
        ),
        (
            "blank region",
            vec![invalid(|rail| rail.region_id = "   ".into())],
            "region",
        ),
        (
            "blank outline",
            vec![invalid(|rail| rail.outline_key = " \t".into())],
            "outline",
        ),
        (
            "anchor range",
            vec![invalid(|rail| rail.anchor = 1.5)],
            "anchor",
        ),
        (
            "anchor finite",
            vec![invalid(|rail| rail.anchor = f64::NAN)],
            "anchor",
        ),
        (
            "length",
            vec![invalid(|rail| rail.length = Some(0.0))],
            "length",
        ),
    ] {
        let mut doc = document();
        use_magnetic_rails(doc.mechanical.as_mut().unwrap());
        let before = doc.clone();
        let error = apply_change(
            &mut doc,
            MechanicalChange::MagneticRail(MagneticRailChange::SetPlacement { rails }),
        )
        .expect_err(name);
        assert!(error.contains(field), "{name}: {error:?} names {field}");
        assert_eq!(doc, before, "{name} mutates nothing");
    }
}

#[test]
fn closure_thread_rejects_empty_designations() {
    let mut doc = document();
    // The thread designation is validated as part of the architecture: an
    // empty or blank designation is rejected by hardware validation.
    fn with_thread(thread: &str) -> EnclosureArchitecture {
        let mut architecture = EnclosureArchitecture::plate_tab_gasket_default();
        if let EnclosureArchitecture::Gasket {
            closure: CaseClosureSpec::Screws { hardware, .. },
            ..
        } = &mut architecture
        {
            hardware.thread = thread.to_owned();
        }
        architecture
    }
    for thread in ["", "   "] {
        assert!(
            apply_change(
                &mut doc,
                MechanicalChange::SetArchitecture(with_thread(thread))
            )
            .is_err(),
            "{thread:?} must error"
        );
    }
    // A valid designation commits and is stored.
    apply_change(
        &mut doc,
        MechanicalChange::SetArchitecture(with_thread("M2.5 × 0.45")),
    )
    .unwrap();
    assert_eq!(screw_hardware(&doc).thread, "M2.5 × 0.45");
}

#[test]
fn mount_positions_enforce_the_coordinate_limit() {
    let limit = boardstudio_contracts::MAX_COORDINATE_MM;
    let mount = |x: f64, y: f64| Mount {
        id: "m".into(),
        at: Vec2 { x, y },
        kind: MountKind::Hole,
        hole_diameter: 2.2,
        boss_diameter: None,
        height: None,
    };
    let mut doc = document();
    let before = doc.clone();
    let error = apply_change(
        &mut doc,
        MechanicalChange::Mount(MountChange::SetSuspensionMounts(vec![mount(
            limit + 1.0,
            0.0,
        )])),
    )
    .expect_err("over-limit collection");
    assert!(error.contains("1,000,000"), "{error:?} names the limit");
    assert_eq!(doc, before);
    apply_change(
        &mut doc,
        MechanicalChange::Mount(MountChange::SetSuspensionMounts(vec![mount(limit, -limit)])),
    )
    .unwrap();
    for at in [
        Vec2 {
            x: limit + 1.0,
            y: 0.0,
        },
        Vec2 {
            x: 0.0,
            y: f64::NAN,
        },
    ] {
        assert!(
            apply_change(
                &mut doc,
                MechanicalChange::Mount(MountChange::SetPosition {
                    collection: MountCollection::Suspension,
                    mount_id: "m".into(),
                    at,
                }),
            )
            .is_err(),
            "{at:?} must error"
        );
    }
    apply_change(
        &mut doc,
        MechanicalChange::Mount(MountChange::SetPosition {
            collection: MountCollection::Suspension,
            mount_id: "m".into(),
            at: Vec2 { x: 1.0, y: 2.0 },
        }),
    )
    .unwrap();
    assert_eq!(stored(&doc).mounts[0].at, Vec2 { x: 1.0, y: 2.0 });
}

#[test]
fn closure_writers_preserve_empty_collections_and_reject_hidden_mounts() {
    use MountChange::{AdoptClosurePositions, SetClosureMounts};
    let mut rigid = document();
    assert_rejected_unchanged(
        &mut rigid,
        board_target(),
        true,
        [MechanicalChange::Mount(AdoptClosurePositions(vec![]))],
    );
    for write in [SetClosureMounts, AdoptClosurePositions] {
        let mut doc = document_with_outline();
        doc.revision = 7;
        doc.mechanical.as_mut().unwrap().architecture =
            EnclosureArchitecture::plate_tab_gasket_default();
        assert_eq!(stored(&doc).closure_mounts, None);
        let clear = MechanicalChange::Mount(write(vec![]));
        assert_eq!(apply_change(&mut doc, clear.clone()).unwrap(), ["board"]);
        assert_eq!(stored(&doc).closure_mounts, Some(vec![]));
        assert!(apply_change(&mut doc, clear.clone()).unwrap().is_empty());

        let saved = ClosureMount::new(ClosureMountKind::GasketScrew, stale_closure_mount("saved"));
        apply_change(
            &mut doc,
            MechanicalChange::Mount(write(vec![saved.clone()])),
        )
        .unwrap();
        assert_eq!(stored(&doc).closure_mounts, Some(vec![saved.clone()]));
        doc.mechanical.as_mut().unwrap().pinned_closure_mount_ids = Some(vec!["saved".into()]);
        let mut invalid = saved.clone();
        invalid.mount.hole_diameter = 0.0;
        assert_rejected_unchanged(
            &mut doc,
            board_target(),
            true,
            [MechanicalChange::Mount(write(vec![invalid]))],
        );

        let wrong = ClosureMount::new(ClosureMountKind::Screw, stale_closure_mount("other"));
        let mismatch = MechanicalChange::Mount(write(vec![wrong]));
        assert_rejected_unchanged(&mut doc, board_target(), true, [mismatch.clone()]);
        use_magnetic_rails(doc.mechanical.as_mut().unwrap());
        assert_rejected_unchanged(
            &mut doc,
            board_target(),
            true,
            [mismatch, MechanicalChange::Mount(write(vec![saved]))],
        );
        apply_change(&mut doc, clear).unwrap();
        assert_eq!(stored(&doc).closure_mounts, Some(vec![]));
        assert_eq!(stored(&doc).pinned_closure_mount_ids, Some(vec![]));
    }
}

#[test]
fn ring_bound_gasket_closures_stay_restricted_while_screws_are_placeable() {
    // Magnetic rails refuse closures.
    let mut doc = document();
    use_magnetic_rails(doc.mechanical.as_mut().unwrap());
    assert!(
        apply_change(
            &mut doc,
            MechanicalChange::Mount(MountChange::Add {
                collection: MountCollection::Closure,
            }),
        )
        .is_err()
    );
    // A new id is refused as an addition; a closure of any kind under an existing id
    // is refused too, rather than stored as a hidden closure the rails never build.
    let rail_doc = doc.clone();
    let addition = apply_change(
        &mut doc,
        MechanicalChange::Mount(MountChange::SetClosureMounts(vec![ClosureMount::new(
            ClosureMountKind::Magnet,
            stale_closure_mount("closure:x"),
        )])),
    )
    .expect_err("rails refuse added closures");
    assert!(
        addition.contains("Adding magnet or rail closures"),
        "{addition}"
    );
    assert_eq!(doc, rail_doc);
    doc.mechanical.as_mut().unwrap().closure_mounts = Some(vec![ClosureMount::new(
        ClosureMountKind::Magnet,
        stale_closure_mount("magnet:saved"),
    )]);
    for kind in [
        ClosureMountKind::Screw,
        ClosureMountKind::GasketScrew,
        ClosureMountKind::Magnet,
    ] {
        let hidden = apply_change(
            &mut doc,
            MechanicalChange::Mount(MountChange::SetClosureMounts(vec![ClosureMount::new(
                kind,
                stale_closure_mount("magnet:saved"),
            )])),
        )
        .expect_err("rails store no discrete closures");
        assert!(hidden.contains("no discrete closure mounts"), "{hidden}");
    }
    // Clearing the list stays available.
    apply_change(
        &mut doc,
        MechanicalChange::Mount(MountChange::SetClosureMounts(Vec::new())),
    )
    .expect("clearing closures under rails");
    // Suspension mounts stay available there.
    apply_change(
        &mut doc,
        MechanicalChange::Mount(MountChange::Add {
            collection: MountCollection::Suspension,
        }),
    )
    .unwrap();

    // Screw closures on a gasket only build on eligible closure-track sites: a
    // free-form add (at the origin) is refused, but saved or automatic closure
    // positions stay editable so placement can move them along the track.
    let mut screws = document();
    let mut arch = crate::model::EnclosureArchitecture::plate_tab_gasket_default();
    if let crate::model::EnclosureArchitecture::Gasket { closure, .. } = &mut arch {
        *closure = crate::model::CaseClosureSpec::default_screws();
    }
    screws.mechanical.as_mut().unwrap().architecture = arch;
    assert!(
        apply_change(
            &mut screws,
            MechanicalChange::Mount(MountChange::Add {
                collection: MountCollection::Closure,
            }),
        )
        .is_err(),
        "a free-form screw closure is not addable on a gasket enclosure"
    );
    apply_change(
        &mut screws,
        MechanicalChange::Mount(MountChange::SetClosureMounts(vec![ClosureMount::new(
            ClosureMountKind::GasketScrew,
            stale_closure_mount("closure:outline-0:0"),
        )])),
    )
    .expect("a screw closure position is editable on a gasket enclosure");
    // A closure of another kind would be stored but never built, so it is refused.
    let screws_before = screws.clone();
    let mismatch = apply_change(
        &mut screws,
        MechanicalChange::Mount(MountChange::SetClosureMounts(vec![ClosureMount::new(
            ClosureMountKind::Screw,
            stale_closure_mount("closure:outline-0:0"),
        )])),
    )
    .expect_err("a rigid screw closure under a gasket-screw closure");
    assert_eq!(
        mismatch,
        "Closure mount closure:outline-0:0 is a screw closure, but this enclosure uses gasket screw closures."
    );
    assert_eq!(screws, screws_before);

    // Discrete-magnet closures keep accepting adopted closure mounts.
    let mut magnets = document();
    let mut architecture = crate::model::EnclosureArchitecture::plate_tab_gasket_default();
    if let crate::model::EnclosureArchitecture::Gasket { closure, .. } = &mut architecture {
        *closure = crate::model::CaseClosureSpec::Magnets {
            diameter_mm: 3.0,
            depth_mm: 2.1,
            step_height_mm: 3.0,
            radial_clearance_mm: 0.15,
            min_per_half: 4,
        };
    }
    magnets.mechanical.as_mut().unwrap().architecture = architecture;
    apply_change(
        &mut magnets,
        MechanicalChange::Mount(MountChange::SetClosureMounts(vec![ClosureMount::new(
            ClosureMountKind::Magnet,
            stale_closure_mount("magnet:outline-0:0"),
        )])),
    )
    .unwrap();

    // Suspension removal stays unavailable on gasket configurations.
    let mut legacy = document();
    legacy.mechanical.as_mut().unwrap().architecture =
        crate::model::EnclosureArchitecture::plate_tab_gasket_default();
    legacy.mechanical.as_mut().unwrap().mounts =
        vec![stale_closure_mount("case-mechanical-mount-9")];
    assert!(
        apply_change(
            &mut legacy,
            MechanicalChange::Mount(MountChange::Remove {
                collection: MountCollection::Suspension,
                mount_id: "case-mechanical-mount-9".into(),
            }),
        )
        .is_err()
    );
    let mut rigid = document();
    rigid.mechanical.as_mut().unwrap().mounts =
        vec![stale_closure_mount("case-mechanical-mount-9")];
    apply_change(
        &mut rigid,
        MechanicalChange::Mount(MountChange::Remove {
            collection: MountCollection::Suspension,
            mount_id: "case-mechanical-mount-9".into(),
        }),
    )
    .unwrap();
}

#[test]
fn closure_insert_preset_clamps_to_the_shorter_insert() {
    // Stretch the thread start and lead-in past a short insert, then apply
    // the m2-3 insert preset through the architecture hardware.
    fn preset_architecture(doc: &ProjectDoc) -> EnclosureArchitecture {
        let mut hardware = screw_hardware(doc).clone();
        hardware.thread_start = 4.5;
        hardware.seat_lead_depth = 4.0;
        let hardware = hardware
            .with_insert_preset("m2-3")
            .expect("a known insert preset");
        let mut architecture = EnclosureArchitecture::plate_tab_gasket_default();
        if let EnclosureArchitecture::Gasket { closure, .. } = &mut architecture {
            *closure = CaseClosureSpec::Screws {
                hardware_id: None,
                hardware: Box::new(hardware),
            };
        }
        architecture
    }

    let mut doc = document();
    doc.mechanical.as_mut().unwrap().architecture =
        EnclosureArchitecture::plate_tab_gasket_default();
    let architecture = preset_architecture(&doc);
    apply_change(&mut doc, MechanicalChange::SetArchitecture(architecture)).unwrap();
    let hardware = screw_hardware(&doc);
    assert_eq!(hardware.insert_length, 3.0);
    assert_eq!(hardware.thread_start, 2.5);
    assert_eq!(hardware.engagement, 0.5);
    assert!(hardware.seat_lead_depth < hardware.seat_depth);
    assert_close(hardware.seat_lead_depth, 3.45);

    // A same-size preset leaves healthy values alone.
    fn plain_preset_architecture(doc: &ProjectDoc) -> EnclosureArchitecture {
        let hardware = screw_hardware(doc)
            .clone()
            .with_insert_preset("m2-3")
            .expect("a known insert preset");
        let mut architecture = EnclosureArchitecture::plate_tab_gasket_default();
        if let EnclosureArchitecture::Gasket { closure, .. } = &mut architecture {
            *closure = CaseClosureSpec::Screws {
                hardware_id: None,
                hardware: Box::new(hardware),
            };
        }
        architecture
    }

    let mut doc = document();
    doc.mechanical.as_mut().unwrap().architecture =
        EnclosureArchitecture::plate_tab_gasket_default();
    let architecture = plain_preset_architecture(&doc);
    apply_change(&mut doc, MechanicalChange::SetArchitecture(architecture)).unwrap();
    let hardware = screw_hardware(&doc);
    assert_eq!(hardware.thread_start, 0.2);
    assert_eq!(hardware.seat_lead_depth, 0.25);
    assert_eq!(hardware.engagement, 2.5);
}

/// The screw closure hardware of a gasket document.
fn screw_hardware(doc: &ProjectDoc) -> &InternalClosureHardware {
    match &stored(doc).architecture {
        EnclosureArchitecture::Gasket { closure, .. } => {
            closure.screw_hardware().expect("screw closure")
        }
        other => panic!("expected a gasket architecture, got {other:?}"),
    }
}

mod reset_tests;

#[test]
fn removing_a_paired_half_raises_the_survivors_identity_floor_like_unlink() {
    // An opening added on the left half joins the pair, so the right half shows an
    // identity its own counter never issued.
    let mut doc = linked_document();
    apply_instance(&mut doc, MechanicalChange::Opening(OpeningChange::Add)).unwrap();
    let own = stored_instance(&doc, "right").next_opening_identity;
    assert!(own < stored_instance(&doc, "left").next_opening_identity);
    let mut unlinked = doc.clone();
    apply_instance(
        &mut unlinked,
        MechanicalChange::Pair(PairChange::Unlink {
            instance_id: "left".into(),
        }),
    )
    .unwrap();
    apply_instance(
        &mut doc,
        MechanicalChange::Pair(PairChange::RemovePhysicalInstance),
    )
    .unwrap();
    let survivor = stored_instance(&doc, "right").next_opening_identity;
    assert!(
        survivor > own,
        "the survivor reserves the pair's identities"
    );
    assert_eq!(
        survivor,
        stored_instance(&unlinked, "right").next_opening_identity,
        "Remove physical instance and Unlink materialize the same identity floor"
    );
}

#[test]
fn leaving_a_gasket_from_a_paired_half_deletes_linked_gasket_closures_from_the_pair() {
    let mut doc = linked_document();
    let pair = &mut doc.hardware.as_mut().unwrap().pairs[0];
    pair.construction.architecture = snug_plate_tab_gasket();
    features::add_linked_feature(
        pair,
        crate::model::MechanicalFeature {
            id: "closure-1".into(),
            kind: MechanicalFeatureKind::ClosureMount,
            author: "left".into(),
            value: MechanicalFeatureValue::ClosureMount {
                closure: crate::model::ClosureMount::new(
                    crate::model::ClosureMountKind::GasketScrew,
                    mount("closure-1", 4.0, 3.0),
                ),
            },
            members: Vec::new(),
        },
    )
    .unwrap();
    // The architecture edit is scoped to shared construction, but leaving the
    // gasket prunes its screw closures, so the linked closure is deleted too.
    // Without a template no closure initialization widens the sync on its own.
    let changed = apply_plain(
        &mut doc,
        instance_target(),
        MechanicalChange::SetArchitecture(EnclosureArchitecture::default()),
    )
    .unwrap();
    let pair = &pairs(&doc)[0];
    assert!(pair.construction.architecture.is_tray());
    assert!(
        pair.features
            .iter()
            .all(|feature| feature.kind != MechanicalFeatureKind::ClosureMount)
    );
    assert!(changed.iter().any(|id| id == "right"), "{changed:?}");
}
