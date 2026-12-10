//! Resetting a scope's case settings to automatic defaults.
use super::*;
use crate::mechanical::edit::types::instance_configuration_mut;

fn reset(doc: &mut ProjectDoc, target: MechanicalTarget) -> Vec<String> {
    apply_edit(doc, target, MechanicalChange::ResetToDefaults, true).unwrap()
}

fn instance_entry<'a>(doc: &'a ProjectDoc, id: &str) -> &'a PhysicalBoardInstance {
    doc.hardware
        .as_ref()
        .unwrap()
        .instances
        .iter()
        .find(|instance| instance.id == id)
        .unwrap()
}

#[test]
fn board_reset_returns_to_auto_and_keeps_pcb_and_layout() {
    let mut doc = document_with_outline();
    doc.mechanical.as_mut().unwrap().mounts = vec![mount("mount-1", 2.0, 3.0)];
    doc.mechanical.as_mut().unwrap().opening_allowance = Some(0.9);
    let before = doc.clone();

    assert_eq!(reset(&mut doc, board_target()), vec!["board"]);
    assert!(doc.mechanical.is_none());
    assert!(!doc.mechanical_disabled);
    let inputs = effective_inputs(&doc, &[], &board_target()).unwrap();
    assert!(inputs.automatic);
    assert_eq!(
        inputs.configuration,
        effective_inputs(
            &ProjectDoc {
                mechanical: None,
                ..before.clone()
            },
            &[],
            &board_target()
        )
        .unwrap()
        .configuration,
        "the reset reads exactly the automatic defaults"
    );
    assert_eq!(doc.boards, before.boards);
    assert_eq!(doc.outline, before.outline);
    assert_eq!(doc.definitions, before.definitions);

    // Already automatic: nothing to reset.
    assert!(reset(&mut doc, board_target()).is_empty());
}

#[test]
fn board_reset_never_clears_another_boards_configuration() {
    let mut doc = document();
    doc.boards.push(board("other", vec![], 1.6));
    doc.mechanical.as_mut().unwrap().board_id = "other".into();
    let before = doc.clone();
    let target = MechanicalTarget::Board {
        board_id: "board".into(),
    };
    assert_eq!(
        evaluate_edit(
            &doc,
            &[],
            &MechanicalEdit {
                target: target.clone(),
                change: MechanicalChange::ResetToDefaults,
                mounting_hole: None,
            },
        ),
        Ok(MechanicalEditDisposition::Unchanged)
    );
    assert!(reset(&mut doc, target).is_empty());
    assert_eq!(doc, before);
}

#[test]
fn instance_reset_leaves_the_sibling_half_and_reserves_identities() {
    let mut doc = mirror_document();
    let right_before = instance_entry(&doc, "right").clone();

    assert_eq!(reset(&mut doc, instance_target()), vec!["left"]);
    assert_eq!(*instance_entry(&doc, "right"), right_before);
    let left = instance_entry(&doc, "left");
    assert!(!left.mechanical_disabled);
    assert!(left.mechanical_identity_reservation.is_some());
    // Auto when the half resolves on its own, otherwise an explicit default.
    match &left.mechanical {
        None => assert!(
            effective_inputs(&doc, &[], &instance_target())
                .unwrap()
                .automatic
        ),
        Some(stored) => assert_eq!(*stored, default_configuration(&doc, "board").unwrap()),
    }
    assert!(instance_config(&doc, "left").mounts.is_empty());
    assert_eq!(
        visible_mount(&doc, "right", "mount-1"),
        Vec2 { x: 7.0, y: 3.0 }
    );
}

#[test]
fn resetting_the_implicit_legacy_source_keeps_inheriting_halves_unchanged() {
    let mut source = edit_configuration();
    source.opening_allowance = Some(0.9);
    source.mounts = vec![mount("mount-1", 2.0, 3.0)];
    let mut doc = document();
    doc.hardware = Some(hardware(
        vec![
            instance(
                "left",
                "board",
                MechanicalConstructionOwnership::Legacy,
                Some(source.clone()),
            ),
            instance(
                "right",
                "board",
                MechanicalConstructionOwnership::Legacy,
                None,
            ),
        ],
        None,
        HardwareTransport::None,
    ));
    let right_before = instance_config(&doc, "right");

    assert_eq!(reset(&mut doc, instance_target()), vec!["left"]);
    assert_eq!(instance_config(&doc, "right"), right_before);
    assert_eq!(
        doc.hardware.as_ref().unwrap().shared_construction,
        Some(source)
    );
    assert_eq!(
        ownership(&doc, "left"),
        MechanicalConstructionOwnership::Local
    );
    assert_ne!(instance_config(&doc, "left").opening_allowance, Some(0.9));
    let left_after = instance_config(&doc, "left");
    let right = MechanicalTarget::Instance {
        instance_id: "right".into(),
    };
    assert_eq!(reset(&mut doc, right), vec!["right"]);
    assert_ne!(instance_config(&doc, "right").opening_allowance, Some(0.9));
    assert_eq!(instance_config(&doc, "left"), left_after);
}

#[test]
fn paired_reset_keeps_pair_owned_features_and_the_other_half() {
    let mut doc = linked_document();
    let pair_before = pairs(&doc).to_vec();
    let right_before = instance_entry(&doc, "right").clone();
    instance_configuration_mut(&mut doc, "left")
        .unwrap()
        .opening_allowance = Some(0.9);

    assert_eq!(reset(&mut doc, instance_target()), vec!["left"]);
    assert_eq!(pairs(&doc), pair_before.as_slice());
    assert_eq!(*instance_entry(&doc, "right"), right_before);
    assert_eq!(
        *stored_instance(&doc, "left"),
        default_configuration(&doc, "board").unwrap()
    );
    assert_eq!(
        ownership(&doc, "left"),
        MechanicalConstructionOwnership::Pair
    );
    assert_point(
        visible_mount(&doc, "left", "mount-1"),
        Vec2 { x: 2.0, y: 3.0 },
    );
    assert_point(
        visible_mount(&doc, "right", "mount-1"),
        Vec2 { x: -2.0, y: 3.0 },
    );

    // The local base already matches the defaults.
    assert!(reset(&mut doc, instance_target()).is_empty());
}
