use super::*;

/// Ported from `first_switch_profile_family_assignment_is_treated_as_a_family_change`.
#[test]
fn the_first_switch_profile_assignment_counts_as_a_family_change() {
    let mut doc = document();
    doc.boards[0].part_ids = vec!["sw".into(), "sw2".into()];
    add_defined_part(
        &mut doc,
        "sw",
        "switch-mx",
        PartKind::Switch,
        Some(mx_generator()),
        None,
    );
    add_defined_part(
        &mut doc,
        "sw2",
        "switch-mx-2",
        PartKind::Switch,
        Some(mx_generator()),
        None,
    );

    assert_eq!(
        set(
            &mut doc,
            assign_switch("switch-mx", MechanicalSwitchFamily::ChocV1),
        )
        .plate_thickness,
        1.3,
        "the first assignment adopts the family's plate thickness"
    );

    assert_eq!(
        set(
            &mut doc,
            assign_switch("switch-mx-2", MechanicalSwitchFamily::ChocV1),
        )
        .plate_thickness,
        1.3,
        "a later same-family assignment keeps the existing thickness"
    );
}

#[test]
fn stabilizer_profile_and_kind_apply() {
    let mut doc = document();
    doc.boards[0].part_ids = vec!["wide".into(), "stab".into()];
    add_defined_part(
        &mut doc,
        "wide",
        "switch-mx",
        PartKind::Switch,
        Some(mx_generator()),
        Some(Vec2 { x: 40.0, y: 20.0 }),
    );
    add_defined_part(&mut doc, "stab", "stab-mx-2u", PartKind::Custom, None, None);

    assert_eq!(
        apply_change(
            &mut doc,
            MechanicalChange::Profile(ProfileChange::AssignStabilizer {
                definition_id: "stab-mx-2u".into(),
                source: MechanicalBuiltinProfile::MxStab2u,
            }),
        )
        .unwrap(),
        vec!["board", "stab-mx-2u"]
    );
    assert_eq!(stored(&doc).profiles.len(), 1);
    assert_eq!(stored(&doc).profiles[0].definition_id, "stab-mx-2u");
    assert_eq!(
        stored(&doc).profiles[0].switch_family,
        Some(MechanicalSwitchFamily::Mx)
    );

    let changed = apply_change(
        &mut doc,
        MechanicalChange::SetStabilizerKind(MechanicalStabilizerOverride {
            profile: None,
            part_id: "wide".into(),
            kind: MechanicalStabilizerKind::PcbMount,
            units: 2.0,
            rotation: None,
        }),
    )
    .unwrap();
    assert_eq!(changed, vec!["board", "wide"]);
    assert_eq!(stored(&doc).stabilizers.as_ref().unwrap().len(), 1);
}

/// Ported from `stabilizer_profile_accepts_a_placed_custom_definition`.
#[test]
fn a_placed_custom_stabilizer_definition_accepts_a_profile() {
    let mut doc = ProjectDoc::empty("doc", "Fixture");
    doc.boards
        .push(board("board", vec!["stabilizer-part".into()]));
    add_defined_part(
        &mut doc,
        "stabilizer-part",
        "stab-mx-2u",
        PartKind::Custom,
        None,
        None,
    );
    doc.mechanical = Some(fixture::mechanical("board"));

    assert_eq!(
        apply_change(
            &mut doc,
            MechanicalChange::Profile(ProfileChange::AssignStabilizer {
                definition_id: "stab-mx-2u".into(),
                source: MechanicalBuiltinProfile::MxStab2u,
            }),
        )
        .unwrap(),
        vec!["board", "stab-mx-2u"]
    );
    assert_eq!(stored(&doc).profiles.len(), 1);
}

#[test]
fn assigned_builtin_stabilizer_tracks_mx_datum_even_with_stale_plate_gap() {
    let mut doc = ProjectDoc::empty("stab-datum", "Stabilizer datum");
    doc.boards
        .push(board("board", vec!["sw1".into(), "stab1".into()]));
    add_defined_part(
        &mut doc,
        "sw1",
        "switch-mx",
        PartKind::Switch,
        Some(mx_generator()),
        None,
    );
    add_defined_part(
        &mut doc,
        "stab1",
        "stab-mx-2u",
        PartKind::Custom,
        None,
        None,
    );
    doc.outline
        .push(boardstudio_core::model::OutlineFeature::Rect {
            id: "board-outline".into(),
            center: Vec2 { x: 0.0, y: 0.0 },
            size: Vec2 { x: 80.0, y: 60.0 },
            radius: 0.0,
            rotation: None,
            anchor_part_id: None,
            operation: boardstudio_core::model::Operation::Add,
        });
    doc.boards[0].outline_ids.push("board-outline".into());
    let mut cfg = fixture::mechanical("board");
    cfg.opening_allowance = None;
    cfg.closure_mounts = Some(vec![]);
    cfg.plate_thickness = 1.5;
    cfg.plate_to_pcb = 5.0;
    doc.mechanical = Some(cfg);

    apply_change(
        &mut doc,
        MechanicalChange::Profile(ProfileChange::AssignStabilizer {
            definition_id: "stab-mx-2u".into(),
            source: MechanicalBuiltinProfile::MxStab2u,
        }),
    )
    .unwrap();
    let stored_profile = stored(&doc)
        .profiles
        .iter()
        .find(|profile| profile.definition_id == "stab-mx-2u")
        .expect("stored stab-mx-2u profile");
    assert_eq!(
        stored_profile.switch_family,
        Some(MechanicalSwitchFamily::Mx)
    );
    assert!((stored_profile.plate_to_pcb - 3.5).abs() < 1e-9);
    let contour = boardstudio_core::model::Contour {
        hole: false,
        points: vec![
            Vec2 { x: -40.0, y: -30.0 },
            Vec2 { x: 40.0, y: -30.0 },
            Vec2 { x: 40.0, y: 30.0 },
            Vec2 { x: -40.0, y: 30.0 },
        ],
    };
    let resolved = boardstudio_core_mechanical::mechanical::resolve(&doc, &[contour]);
    assert!(
        !resolved.generation_blocked,
        "resolved assembly must not fail stabilizer engagement: {:?}",
        resolved.diagnostics
    );
    assert!(
        !resolved
            .diagnostics
            .iter()
            .any(|f| f.id.starts_with("mechanical:engagement:")),
        "unexpected engagement diagnostic: {:?}",
        resolved.diagnostics
    );
}

/// Ported from
/// `assigned_custom_profile_updates_geometry_and_removes_by_current_definition`.
#[test]
fn profile_update_and_removal_follow_the_current_definition() {
    let mut doc = document();
    doc.boards[0].part_ids = vec!["part".into()];
    let mut definition = part_definition("imported", PartKind::Custom, None);
    definition.kicad_source = Some(KicadSource {
        format_version: 1,
        source: "(footprint \"custom\")".into(),
    });
    doc.definitions.push(definition);
    doc.parts.push(part("part", "imported", None));

    let unrelated = part_profile("library-switch", "Library MX fit");
    doc.mechanical
        .as_mut()
        .unwrap()
        .profiles
        .push(unrelated.clone());

    assert_eq!(
        apply_change(
            &mut doc,
            MechanicalChange::Profile(ProfileChange::AssignImportedGeometry {
                definition_id: "imported".into(),
            }),
        )
        .unwrap(),
        vec!["board", "imported"]
    );
    assert_eq!(stored(&doc).profiles.len(), 2);
    assert_eq!(stored(&doc).profiles[1].source, "KiCad imported");

    let mut updated = stored(&doc).profiles[1].clone();
    updated.cutouts = vec![vec![
        Vec2 { x: -9.4, y: 9.5 },
        Vec2 { x: 9.5, y: 9.5 },
        Vec2 { x: 9.5, y: -9.5 },
    ]];
    updated.source_geometry = Some(MechanicalProfileSource {
        text: "(footprint \"custom\")".into(),
        sha256: "sha".into(),
        mappings: vec![],
        source_ids: vec!["geometry-70".into()],
    });
    assert_eq!(
        apply_change(
            &mut doc,
            MechanicalChange::Profile(ProfileChange::Update(updated.clone())),
        )
        .unwrap(),
        vec!["board", "imported"]
    );
    assert_eq!(stored(&doc).profiles[1], updated);

    assert_eq!(
        apply_change(
            &mut doc,
            MechanicalChange::Profile(ProfileChange::Remove {
                definition_id: "imported".into(),
            }),
        )
        .unwrap(),
        vec!["board", "imported"]
    );
    assert_eq!(stored(&doc).profiles, vec![unrelated.clone()]);
    assert!(
        apply_change(
            &mut doc,
            MechanicalChange::Profile(ProfileChange::Remove {
                definition_id: "imported".into(),
            }),
        )
        .unwrap_err()
        .contains("no longer assigned")
    );

    set(
        &mut doc,
        MechanicalChange::Profile(ProfileChange::Remove {
            definition_id: "library-switch".into(),
        }),
    );
    assert!(stored(&doc).profiles.is_empty());
}

/// Ported from `profile_assignment_rejects_a_different_board_and_duplicate_target`.
#[test]
fn profile_assignment_rejects_a_part_on_another_board_and_a_duplicate_target() {
    // The switch definition is placed on another board, so it is not an eligible
    // profile target for this board.
    let mut other = document();
    other.boards.push(board("other", vec!["sw".into()]));
    add_defined_part(
        &mut other,
        "sw",
        "switch-mx",
        PartKind::Switch,
        Some(mx_generator()),
        None,
    );
    let before = stored(&other).clone();
    assert!(
        apply_change(
            &mut other,
            assign_switch("switch-mx", MechanicalSwitchFamily::Mx),
        )
        .unwrap_err()
        .contains("not available")
    );
    assert_eq!(stored(&other), &before);

    // The same definition cannot be assigned twice.
    let mut duplicate = document();
    duplicate.boards[0].part_ids = vec!["sw".into()];
    add_defined_part(
        &mut duplicate,
        "sw",
        "switch-mx",
        PartKind::Switch,
        Some(mx_generator()),
        None,
    );
    duplicate
        .mechanical
        .as_mut()
        .unwrap()
        .profiles
        .push(part_profile("switch-mx", "fixture"));
    assert!(
        apply_change(
            &mut duplicate,
            assign_switch("switch-mx", MechanicalSwitchFamily::Mx),
        )
        .unwrap_err()
        .contains("already assigned")
    );
}

#[test]
fn an_instance_target_persists_to_that_instance() {
    let mut doc = document();
    let mut instance = session::paired_instance(
        "left",
        "board",
        "controller",
        Some(fixture::mechanical("board")),
        MechanicalConstructionOwnership::Local,
    );
    instance.name = "Left".into();
    instance.mechanical.as_mut().unwrap().wall_thickness = 2.0;
    doc.hardware = Some(hardware(vec![instance], HardwareTransport::None));

    let changed = apply_instance(
        &mut doc,
        session::dimension_change(MechanicalDimension::WallThickness, 3.0),
    )
    .unwrap();
    assert_eq!(changed, vec!["left"]);
    assert_eq!(
        doc.hardware.as_ref().unwrap().instances[0]
            .mechanical
            .as_ref()
            .unwrap()
            .wall_thickness,
        3.0
    );
    assert_eq!(
        stored(&doc).wall_thickness,
        2.0,
        "the canonical configuration is untouched"
    );
}

#[test]
fn vanished_or_ineligible_targets_error() {
    let mut doc = ProjectDoc::empty("doc", "Fixture");
    doc.boards.push(board("board", vec![]));
    // An eligible board with no stored configuration resolves the Core-owned
    // defaults, so a settings edit applies to them instead of erroring. The adapter
    // no longer needs its own `initial_settings` builder.
    let changed = apply_change(
        &mut doc,
        session::dimension_change(MechanicalDimension::WallThickness, 3.0),
    )
    .unwrap();
    assert_eq!(changed, vec!["board"]);
    assert_eq!(stored(&doc).wall_thickness, 3.0);
    // A board that is not in the document stays ineligible.
    let missing = apply(
        &mut doc,
        &[],
        &session::mechanical_edit(
            MechanicalTarget::Board {
                board_id: "ghost".into(),
            },
            MechanicalChange::Enable,
            false,
        ),
    );
    assert!(missing.is_err(), "{missing:?}");
    assert!(
        apply_instance(&mut doc, MechanicalChange::Enable).is_err(),
        "an unknown instance is unavailable"
    );
}

#[test]
fn outline_classification_covers_the_projection_changes() {
    for (change, expected) in [
        (MechanicalChange::SetMethod(PlateMethod::Cnc), false),
        (
            session::dimension_change(MechanicalDimension::WallThickness, 3.0),
            false,
        ),
        (MechanicalChange::Enable, true),
        (MechanicalChange::Opening(OpeningChange::Add), true),
        (
            session::dimension_change(MechanicalDimension::Clearance, 0.4),
            true,
        ),
        (assign_switch("switch-mx", MechanicalSwitchFamily::Mx), true),
    ] {
        assert_eq!(affects_outline(&change), expected, "{change:?}");
        assert_eq!(requires_projection(&change), expected, "{change:?}");
    }
}

#[test]
fn floating_pcb_gasket_switch_recomputes_the_outline_without_hole_projection() {
    // Switching to a floating-PCB gasket auto-places BoardStudio:GasketTab parts,
    // which union into the PCB outline, but needs no closure-hole template.
    let pcb_gasket = MechanicalChange::SetArchitecture(EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Pcb,
        plate_mode: PlateMode::Plated,
        compression: GasketCompressionSpec::poron_default(),
        closure: CaseClosureSpec::default_screws(),
        tuning: GasketTuningSpec::default(),
        pad: GasketPadSpec::default(),
        two_piece: None,
    });
    assert!(affects_outline(&pcb_gasket));
    assert!(!requires_projection(&pcb_gasket));
    // Leaving PCB-carried gaskets removes auto-placed GT tabs, so any
    // SetArchitecture can affect the outline.
    let plate_gasket = MechanicalChange::SetArchitecture(EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Plate,
        plate_mode: PlateMode::Plated,
        compression: GasketCompressionSpec::poron_default(),
        closure: CaseClosureSpec::default_screws(),
        tuning: GasketTuningSpec::default(),
        pad: GasketPadSpec::default(),
        two_piece: None,
    });
    assert!(affects_outline(&plate_gasket));
    assert!(!requires_projection(&plate_gasket));
}
