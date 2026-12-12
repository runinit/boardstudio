use super::*;

#[test]
fn mount_collections_keep_explicit_empty_and_initialize_absent_ones() {
    // A deliberate explicit empty collection is preserved and never re-initialized.
    let mut doc = document();
    assert_eq!(stored(&doc).closure_mounts, Some(vec![]));
    assert_eq!(
        set(
            &mut doc,
            MechanicalChange::SetDimension {
                field: MechanicalDimension::WallThickness,
                value: 3.0,
            },
        )
        .closure_mounts,
        Some(vec![]),
        "an unrelated change preserves a deliberate explicit empty collection"
    );
    assert!(
        apply_change(
            &mut doc,
            MechanicalChange::Mount(MountChange::SetMountCollection {
                collection: MountCollection::Closure,
                mounts: vec![],
            }),
        )
        .unwrap()
        .is_empty(),
        "repeating the explicit empty value is a no-op"
    );

    // An absent collection becomes the explicit empty value on request.
    let mut absent = document_with_outline();
    assert!(stored(&absent).closure_mounts.is_none());
    assert_eq!(
        apply_change(
            &mut absent,
            MechanicalChange::Mount(MountChange::SetMountCollection {
                collection: MountCollection::Closure,
                mounts: vec![],
            }),
        )
        .unwrap(),
        vec!["board"]
    );
    assert_eq!(stored(&absent).closure_mounts, Some(vec![]));
    assert!(
        absent
            .parts
            .iter()
            .all(|part| !part.id.starts_with("case-closure/")),
        "an explicit empty collection projects no clearance parts"
    );

    // A closure mount added to an explicit empty collection projects its clearance part.
    let changed = apply_change(
        &mut doc,
        MechanicalChange::Mount(MountChange::Add {
            collection: MountCollection::Closure,
        }),
    )
    .unwrap();
    assert!(changed.contains(&"board".to_string()));
    assert!(changed.contains(&"case-mechanical-mount-1".to_string()));
    assert!(
        changed.iter().any(|id| id.starts_with("case-closure/")),
        "the added closure mount projects a generated clearance part"
    );
    assert_eq!(stored(&doc).closure_mounts.as_ref().unwrap().len(), 1);
}

#[test]
fn mount_editing_reports_the_mount_id() {
    let mut doc = document();
    assert_eq!(
        apply_change(
            &mut doc,
            MechanicalChange::Mount(MountChange::Add {
                collection: MountCollection::Suspension,
            }),
        )
        .unwrap(),
        vec!["board", "case-mechanical-mount-1"]
    );
    assert_eq!(
        apply_change(
            &mut doc,
            MechanicalChange::Mount(MountChange::SetHoleDiameter {
                collection: MountCollection::Suspension,
                mount_id: "case-mechanical-mount-1".into(),
                value: 3.0,
            }),
        )
        .unwrap(),
        vec!["board", "case-mechanical-mount-1"]
    );
    assert_eq!(stored(&doc).mounts[0].hole_diameter, 3.0);
    assert_eq!(
        set(
            &mut doc,
            MechanicalChange::Mount(MountChange::SetPosition {
                collection: MountCollection::Suspension,
                mount_id: "case-mechanical-mount-1".into(),
                at: Vec2 { x: 4.0, y: 5.0 },
            }),
        )
        .mounts[0]
            .at,
        Vec2 { x: 4.0, y: 5.0 }
    );
    assert_eq!(
        set(
            &mut doc,
            MechanicalChange::Mount(MountChange::SetKind {
                collection: MountCollection::Suspension,
                mount_id: "case-mechanical-mount-1".into(),
                kind: MountKind::Boss,
            }),
        )
        .mounts[0]
            .kind,
        MountKind::Boss
    );
    assert_eq!(
        apply_change(
            &mut doc,
            MechanicalChange::Mount(MountChange::Remove {
                collection: MountCollection::Suspension,
                mount_id: "case-mechanical-mount-1".into(),
            }),
        )
        .unwrap(),
        vec!["board", "case-mechanical-mount-1"]
    );
    assert!(stored(&doc).mounts.is_empty());
}

#[test]
fn openings_and_vertices_apply_and_report_opening_ids() {
    let mut doc = document();
    assert_eq!(
        apply_change(&mut doc, MechanicalChange::Opening(OpeningChange::Add)).unwrap(),
        vec!["board", "opening-1"]
    );
    let opening = &stored(&doc).openings.as_ref().unwrap()[0];
    assert_eq!(opening.id, "opening-1");
    assert_eq!(opening.z, 0.0);
    assert_eq!(opening.height, 10.0);
    assert_eq!(opening.vertices.len(), 4);
    assert_eq!(opening.vertices[0].id, "vertex-1");
    assert_eq!(opening.vertices[0].point, Vec2 { x: -2.5, y: -2.5 });

    assert_eq!(
        apply_change(
            &mut doc,
            MechanicalChange::Opening(OpeningChange::SetHeight {
                opening_id: "opening-1".into(),
                height: 12.0,
            }),
        )
        .unwrap(),
        vec!["board", "opening-1"]
    );
    assert_eq!(stored(&doc).openings.as_ref().unwrap()[0].height, 12.0);
    assert_eq!(
        apply_change(
            &mut doc,
            MechanicalChange::Opening(OpeningChange::AddVertex {
                opening_id: "opening-1".into(),
            }),
        )
        .unwrap(),
        vec!["board", "opening-1", "vertex-5"]
    );
    assert_eq!(stored(&doc).openings.as_ref().unwrap()[0].vertices.len(), 5);
    assert_eq!(
        set(
            &mut doc,
            MechanicalChange::Opening(OpeningChange::RemoveVertex {
                opening_id: "opening-1".into(),
                vertex_id: "vertex-1".into(),
            }),
        )
        .openings
        .as_ref()
        .unwrap()[0]
            .vertices
            .len(),
        4
    );
    assert_eq!(
        apply_change(
            &mut doc,
            MechanicalChange::Opening(OpeningChange::Remove {
                opening_id: "opening-1".into(),
            }),
        )
        .unwrap(),
        vec!["board", "opening-1"]
    );
    assert!(stored(&doc).openings.as_ref().unwrap().is_empty());
}

#[test]
fn gasket_support_dimension_placement_unlinked_and_reset_apply() {
    let mut doc = document();
    switch_to_gasket(&mut doc);
    doc.mechanical.as_mut().unwrap().gasket_supports = vec![anchor("left:0", 0.25)];

    assert_eq!(
        set(
            &mut doc,
            MechanicalChange::GasketSupport(GasketSupportChange::SetLength {
                support_id: "left:0".into(),
                anchors: vec![anchor("left:0", 0.25)],
                value: 20.0,
            }),
        )
        .gasket_supports[0]
            .length
            .unwrap(),
        20.0
    );
    for invalid_length in [4.0, 10.0, 15.0, 25.0] {
        assert!(
            apply_change(
                &mut doc,
                MechanicalChange::GasketSupport(GasketSupportChange::SetLength {
                    support_id: "left:0".into(),
                    anchors: vec![anchor("left:0", 0.25)],
                    value: invalid_length,
                }),
            )
            .is_err(),
            "expected {invalid_length} mm cut length to be rejected"
        );
    }
    assert_eq!(
        set(
            &mut doc,
            MechanicalChange::GasketSupport(GasketSupportChange::SetLength {
                support_id: "left:0".into(),
                anchors: vec![anchor("left:0", 0.25)],
                value: 30.0,
            }),
        )
        .gasket_supports[0]
            .length
            .unwrap(),
        30.0
    );
    assert_eq!(
        apply_change(
            &mut doc,
            MechanicalChange::GasketSupport(GasketSupportChange::SetPlacement {
                support_id: "left:0".into(),
                anchors: vec![anchor("left:0", 0.4)],
            }),
        )
        .unwrap(),
        vec!["board", "left:0"]
    );
    assert_eq!(stored(&doc).gasket_supports[0].anchor, 0.4);
    assert_eq!(
        apply_change(
            &mut doc,
            MechanicalChange::GasketSupport(GasketSupportChange::Unlink {
                support_id: "left:0".into(),
                pair_id: None,
                anchors: vec![anchor("left:0", 0.4)],
            }),
        )
        .unwrap(),
        vec!["board", "left:0"]
    );
    assert!(
        stored(&doc).gasket_supports[0].unlinked,
        "an unlinked support keeps its saved placement"
    );
    assert_eq!(
        apply_change(
            &mut doc,
            MechanicalChange::GasketSupport(GasketSupportChange::Reset),
        )
        .unwrap(),
        vec!["board"]
    );
    assert!(
        stored(&doc).gasket_supports.is_empty(),
        "reset clears the saved gasket supports"
    );
}

#[test]
fn gasket_support_placement_accepts_saved_non_standard_length() {
    let mut doc = document();
    switch_to_gasket(&mut doc);
    let legacy = |position| MechanicalGasketAnchor {
        length: Some(12.0),
        ..anchor("left:0", position)
    };
    doc.mechanical.as_mut().unwrap().gasket_supports = vec![legacy(0.25)];

    assert_eq!(
        apply_change(
            &mut doc,
            MechanicalChange::GasketSupport(GasketSupportChange::SetPlacement {
                support_id: "left:0".into(),
                anchors: vec![legacy(0.4)],
            }),
        )
        .unwrap(),
        vec!["board", "left:0"]
    );
    let support = &stored(&doc).gasket_supports[0];
    assert_eq!(support.anchor, 0.4);
    assert_eq!(support.length, Some(12.0));
}

/// Ported from `legacy_gasket_support_resize_preserves_saved_anchor_metadata`.
#[test]
fn legacy_gasket_support_resize_preserves_saved_anchor_metadata() {
    let mut doc = document();
    switch_to_gasket(&mut doc);
    doc.mechanical.as_mut().unwrap().part_processes = Some(vec![]);
    let anchors = vec![anchor("left:0", 0.25), anchor("right:0", 0.75)];
    doc.mechanical.as_mut().unwrap().gasket_supports = anchors.clone();

    set(
        &mut doc,
        MechanicalChange::GasketSupport(GasketSupportChange::SetLength {
            support_id: "left:0".into(),
            anchors,
            value: 20.0,
        }),
    );

    let supports = &stored(&doc).gasket_supports;
    assert_eq!(supports.len(), 2);
    for support in supports {
        assert_eq!(support.length, Some(20.0));
        assert_eq!(support.width, Some(3.0), "the width is untouched");
        assert_eq!(
            support.placement,
            Some(GasketPlacement::User),
            "the saved user placement is preserved"
        );
        assert!(!support.unlinked);
    }
    assert_eq!(supports[0].anchor, 0.25);
    assert_eq!(supports[1].anchor, 0.75);
}

#[test]
fn method_mount_style_and_frame_switches_apply() {
    let rigid = |bottom_style, middle_frame, integrated_plate_frame| {
        MechanicalChange::SetArchitecture(EnclosureArchitecture::Rigid {
            integrated_plate_frame,
            bottom_style,
            middle_frame,
        })
    };
    let mut doc = document();
    assert_eq!(
        set(&mut doc, MechanicalChange::SetMethod(PlateMethod::Cnc)).method,
        PlateMethod::Cnc
    );
    let sheet = set(&mut doc, rigid(MechanicalBottomStyle::Sheet, false, false));
    assert!(matches!(
        sheet.architecture,
        EnclosureArchitecture::Rigid {
            bottom_style: MechanicalBottomStyle::Sheet,
            middle_frame: false,
            integrated_plate_frame: false,
        }
    ));
    let framed = set(&mut doc, rigid(MechanicalBottomStyle::Sheet, true, true));
    assert!(matches!(
        framed.architecture,
        EnclosureArchitecture::Rigid {
            middle_frame: true,
            integrated_plate_frame: true,
            ..
        }
    ));

    let mut compression = GasketCompressionSpec::poron_default();
    compression.downward_travel_mm = 0.1;
    set(
        &mut doc,
        MechanicalChange::SetArchitecture(EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Plate,
            plate_mode: PlateMode::Plated,
            compression,
            closure: CaseClosureSpec::default_screws(),
            tuning: GasketTuningSpec::default(),
            pad: GasketPadSpec::default(),
            two_piece: None,
        }),
    );
    let gasket = stored(&doc);
    assert!(gasket.architecture.is_gasket());
    assert_eq!(
        gasket
            .architecture
            .gasket_compression()
            .expect("gasket compression")
            .downward_travel_mm,
        0.1
    );
    assert!(matches!(
        gasket.architecture,
        EnclosureArchitecture::Gasket {
            closure: CaseClosureSpec::Screws { .. },
            ..
        }
    ));
    assert!(
        !matches!(
            gasket.architecture,
            EnclosureArchitecture::Rigid {
                integrated_plate_frame: true,
                ..
            }
        ),
        "a gasket architecture carries no integrated plate frame"
    );
}

/// Ported from
/// `manufacturing_process_edits_route_standard_thickness_and_preserve_other_targets`.
#[test]
fn process_overrides_route_standard_thickness_and_preserve_other_targets() {
    let mut doc = document();
    doc.mechanical.as_mut().unwrap().part_processes = Some(vec![
        MechanicalPartProcess {
            part_id: "plate".into(),
            method: PlateMethod::Printed,
            material: "ABS".into(),
            thickness: Some(1.5),
            profile: None,
            constraints_version: "2026-09-24".into(),
        },
        MechanicalPartProcess {
            part_id: "bottom".into(),
            method: PlateMethod::Printed,
            material: "PLA".into(),
            thickness: Some(3.0),
            profile: None,
            constraints_version: "2026-09-24".into(),
        },
    ]);

    assert_eq!(
        set(
            &mut doc,
            MechanicalChange::Process(ProcessChange::SetThickness {
                part_id: "plate".into(),
                thickness: 2.2,
            }),
        )
        .plate_thickness,
        2.2
    );
    assert_eq!(
        stored(&doc).part_processes.as_ref().unwrap()[0].thickness,
        Some(2.2)
    );
    assert_eq!(
        stored(&doc).part_processes.as_ref().unwrap()[1].thickness,
        Some(3.0),
        "the unrelated bottom target keeps its thickness"
    );

    set(
        &mut doc,
        MechanicalChange::Process(ProcessChange::SetMethod {
            part_id: "plate".into(),
            method: PlateMethod::Cnc,
        }),
    );
    let processes = stored(&doc).part_processes.as_ref().unwrap();
    assert_eq!(stored(&doc).method, PlateMethod::Cnc);
    assert_eq!(processes[0].material, "Aluminium");
    assert_eq!(processes[1].material, "Aluminium");
    assert_eq!(processes[0].constraints_version, "2026-09-24");

    assert!(
        apply_change(
            &mut doc,
            MechanicalChange::Process(ProcessChange::SetMaterial {
                part_id: "plate".into(),
                material: "PLA".into(),
            }),
        )
        .is_err(),
        "PLA is not available for CNC"
    );

    assert_eq!(
        apply_change(
            &mut doc,
            MechanicalChange::Process(ProcessChange::RemoveOverride {
                part_id: "plate".into(),
            }),
        )
        .unwrap(),
        vec!["board", "plate"]
    );
    let remaining = stored(&doc).part_processes.as_ref().unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].part_id, "bottom");
}

/// Ported from `plate_process_thickness_matches_dimension_profile_and_default_foam_sync`.
#[test]
fn plate_process_thickness_matches_the_dimension_route_and_foam_default() {
    let mut base = document();
    {
        let mechanical = base.mechanical.as_mut().unwrap();
        mechanical.plate_foam_thickness = default_plate_foam_thickness(3.5);
        mechanical.profiles.push(MechanicalPartProfile {
            source_geometry: None,
            pcb_holes: None,
            clearance_volumes: None,
            openings: None,
            clearances: None,
            supported_thickness: None,
            switch_family: Some(MechanicalSwitchFamily::Mx),
            socket: None,
            definition_id: "mx-switch".into(),
            source: "fixture MX profile".into(),
            cutouts: vec![],
            plate_to_pcb: 3.5,
        });
        mechanical.part_processes = Some(vec![MechanicalPartProcess {
            part_id: "plate".into(),
            method: PlateMethod::Printed,
            material: "PLA".into(),
            thickness: Some(1.5),
            profile: None,
            constraints_version: "2026-09-24".into(),
        }]);
    }

    let mut process_route = base.clone();
    let mut dimension_route = base;
    apply_change(
        &mut process_route,
        MechanicalChange::Process(ProcessChange::SetThickness {
            part_id: "plate".into(),
            thickness: 2.5,
        }),
    )
    .unwrap();
    apply_change(
        &mut dimension_route,
        MechanicalChange::SetDimension {
            field: MechanicalDimension::PlateThickness,
            value: 2.5,
        },
    )
    .unwrap();

    assert_eq!(
        stored(&process_route).plate_to_pcb,
        stored(&dimension_route).plate_to_pcb
    );
    assert_eq!(
        stored(&process_route).profiles,
        stored(&dimension_route).profiles
    );
    assert_eq!(
        stored(&process_route).plate_foam_thickness,
        stored(&dimension_route).plate_foam_thickness
    );
    assert_eq!(
        stored(&process_route).part_processes,
        stored(&dimension_route).part_processes
    );
    assert_eq!(stored(&process_route).plate_to_pcb, 2.5);
    assert_eq!(stored(&process_route).plate_foam_thickness, 2.3);
    assert_eq!(stored(&dimension_route).plate_to_pcb, 2.5);
    assert_eq!(stored(&dimension_route).plate_foam_thickness, 2.3);
}

#[test]
fn switch_profile_assignment_and_family_change_apply() {
    let mut doc = document();
    doc.boards[0].part_ids = vec!["sw".into()];
    doc.definitions.push(part_definition(
        "switch-mx",
        PartKind::Switch,
        Some(mx_generator()),
    ));
    doc.parts.push(part("sw", "switch-mx", None));

    let changed = apply_change(
        &mut doc,
        MechanicalChange::Profile(ProfileChange::AssignSwitch {
            definition_id: "switch-mx".into(),
            family: MechanicalSwitchFamily::ChocV1,
        }),
    )
    .unwrap();
    assert_eq!(changed, vec!["board", "switch-mx"]);
    assert_eq!(stored(&doc).plate_thickness, 1.3);
    assert_eq!(stored(&doc).plate_to_pcb, 2.2);
    assert_eq!(stored(&doc).plate_foam_thickness, 2.0);
    assert_eq!(stored(&doc).profiles.len(), 1);
    assert_eq!(
        stored(&doc).profiles[0].switch_family,
        Some(MechanicalSwitchFamily::ChocV1)
    );

    assert!(
        apply_change(
            &mut doc,
            MechanicalChange::Profile(ProfileChange::AssignSwitch {
                definition_id: "switch-mx".into(),
                family: MechanicalSwitchFamily::ChocV1,
            }),
        )
        .unwrap_err()
        .contains("already assigned")
    );

    assert_eq!(
        apply_change(
            &mut doc,
            MechanicalChange::Profile(ProfileChange::SetSwitchFamily {
                definition_id: "switch-mx".into(),
                family: MechanicalSwitchFamily::Mx,
            }),
        )
        .unwrap(),
        vec!["board", "switch-mx"]
    );
    assert_eq!(stored(&doc).plate_thickness, 1.5);
    assert_eq!(stored(&doc).plate_to_pcb, 3.5);
    assert_eq!(
        stored(&doc).profiles[0].switch_family,
        Some(MechanicalSwitchFamily::Mx)
    );

    assert_eq!(
        apply_change(
            &mut doc,
            MechanicalChange::Profile(ProfileChange::Remove {
                definition_id: "switch-mx".into(),
            }),
        )
        .unwrap(),
        vec!["board", "switch-mx"]
    );
    assert!(stored(&doc).profiles.is_empty());
}
