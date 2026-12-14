use super::*;
use boardstudio_core::model::ExteriorProfileSpec;

#[test]
fn battery_follow_underside_toggles_and_requires_an_envelope() {
    let mut doc = document();
    // No envelope yet: the change is rejected and mutates nothing.
    assert!(
        apply_change(
            &mut doc,
            MechanicalChange::Battery(BatteryChange::SetFollowUnderside(true)),
        )
        .is_err()
    );
    assert!(stored(&doc).battery.is_none());

    doc.mechanical.as_mut().unwrap().battery = Some(MechanicalBattery {
        cable_width: Some(2.0),
        size: Vec3 {
            x: 30.0,
            y: 20.0,
            z: 6.0,
        },
        at: Vec2 { x: 0.0, y: 0.0 },
        cable_exit: Vec2 { x: 0.0, y: 0.0 },
        angle_deg: 0.0,
        recess_in_wedge: true,
        follow_underside: false,
        recess_in_floor: false,
        preset: None,
        placement: boardstudio_core::model::BatteryPlacement::Manual,
    });
    assert_eq!(
        apply_change(
            &mut doc,
            MechanicalChange::Battery(BatteryChange::SetFollowUnderside(true)),
        )
        .unwrap(),
        vec!["board"]
    );
    assert!(stored(&doc).battery.as_ref().unwrap().follow_underside);
    set(
        &mut doc,
        MechanicalChange::Battery(BatteryChange::SetFollowUnderside(false)),
    );
    assert!(!stored(&doc).battery.as_ref().unwrap().follow_underside);
}

#[test]
fn exterior_profile_tenting_angle_commits_and_rejects_out_of_range() {
    let mut doc = document();
    let valid = ExteriorProfileSpec {
        typing_angle_deg: 6.0,
        tenting_angle_deg: 10.0,
        ..ExteriorProfileSpec::default()
    };
    assert_eq!(
        apply_change(
            &mut doc,
            MechanicalChange::SetExteriorProfile(valid.clone())
        )
        .unwrap(),
        vec!["board"]
    );
    assert_eq!(stored(&doc).exterior_profile, valid);
    for tenting in [25.0, -25.0, f64::NAN] {
        let before = stored(&doc).exterior_profile.clone();
        assert!(
            apply_change(
                &mut doc,
                MechanicalChange::SetExteriorProfile(ExteriorProfileSpec {
                    tenting_angle_deg: tenting,
                    ..ExteriorProfileSpec::default()
                }),
            )
            .is_err(),
            "tenting {tenting} must be rejected"
        );
        assert_eq!(stored(&doc).exterior_profile, before);
    }
}

#[test]
fn dimensions_apply_and_report_the_configuration_owner() {
    let mut doc = document();
    assert_eq!(
        apply_change(
            &mut doc,
            MechanicalChange::SetDimension {
                field: MechanicalDimension::WallThickness,
                value: 3.0,
            },
        )
        .unwrap(),
        vec!["board"]
    );
    assert_eq!(stored(&doc).wall_thickness, 3.0);
    assert_eq!(
        set(
            &mut doc,
            MechanicalChange::SetDimension {
                field: MechanicalDimension::BottomThickness,
                value: 2.5,
            },
        )
        .bottom_thickness,
        2.5
    );
    assert_eq!(
        set(
            &mut doc,
            MechanicalChange::SetDimension {
                field: MechanicalDimension::PcbThickness,
                value: 1.2,
            },
        )
        .pcb_thickness,
        1.2
    );
}

#[test]
fn a_change_equal_to_the_accepted_value_is_a_no_op() {
    let mut doc = document();
    let before = stored(&doc).clone();
    let changed = apply_change(
        &mut doc,
        MechanicalChange::SetDimension {
            field: MechanicalDimension::WallThickness,
            value: 2.0,
        },
    )
    .unwrap();
    assert!(changed.is_empty());
    assert_eq!(stored(&doc), &before);
}

#[test]
fn malformed_dimensions_error_and_mutate_nothing() {
    let mut doc = document();
    let before = stored(&doc).clone();
    assert!(
        apply_change(
            &mut doc,
            MechanicalChange::SetDimension {
                field: MechanicalDimension::WallThickness,
                value: -1.0,
            },
        )
        .is_err()
    );
    assert_eq!(stored(&doc), &before);
    assert!(
        apply_change(
            &mut doc,
            MechanicalChange::Battery(BatteryChange::SetSize(Vec3 {
                x: 30.0,
                y: 6.0,
                z: 0.0,
            })),
        )
        .is_err(),
        "a battery size with no envelope errors"
    );
    assert_eq!(stored(&doc), &before);

    set(&mut doc, MechanicalChange::Opening(OpeningChange::Add));
    let before = stored(&doc).clone();
    assert!(
        apply_change(
            &mut doc,
            MechanicalChange::Opening(OpeningChange::SetHeight {
                opening_id: "missing".into(),
                height: 4.0,
            }),
        )
        .is_err()
    );
    assert_eq!(stored(&doc), &before);
}

#[test]
fn enable_and_disable_create_and_clear_the_configuration() {
    let mut doc = ProjectDoc::empty("doc", "Fixture");
    doc.boards.push(board("board", vec![]));

    let changed = apply_change(&mut doc, MechanicalChange::Enable).unwrap();
    assert_eq!(changed, vec!["board"]);
    let created = stored(&doc).clone();
    assert_eq!(created.board_id, "board");
    assert_eq!(created.method, PlateMethod::Printed);
    assert_eq!(created.architecture, EnclosureArchitecture::default());
    assert_eq!(created.plate_thickness, 1.5);
    assert_eq!(created.wall_thickness, 2.0);
    // Acoustic foam is on by default: MX fallback gap 3.5 mm derives 3.0 mm
    // plate foam, and the bottom foam uses the shared 1.5 mm default.
    assert_eq!(created.plate_foam_thickness, 3.0);
    assert_eq!(created.bottom_foam_thickness, 1.5);
    assert_eq!(created.part_processes.as_ref().unwrap().len(), 4);
    assert_eq!(
        created.closure_mounts,
        Some(vec![]),
        "enabling initializes the absent closure collection from the resolved assembly"
    );

    assert!(
        apply_change(&mut doc, MechanicalChange::Enable)
            .unwrap()
            .is_empty(),
        "enabling an already enabled target is a no-op"
    );

    let changed = apply_change(&mut doc, MechanicalChange::Disable).unwrap();
    assert_eq!(changed, vec!["board"]);
    assert!(doc.mechanical.is_none());
    assert!(
        apply_change(&mut doc, MechanicalChange::Disable)
            .unwrap()
            .is_empty()
    );
}

/// Ported from `enabling_wired_battery_uses_reference_defaults_without_changing_other_settings`.
#[test]
fn enabling_a_wired_battery_uses_reference_defaults_and_preserves_other_settings() {
    let mut doc = document();
    let before = stored(&doc).clone();

    set(
        &mut doc,
        MechanicalChange::Battery(BatteryChange::SetEnabled(true)),
    );

    let after = stored(&doc);
    assert_eq!(
        after.battery,
        Some(MechanicalBattery {
            cable_width: Some(2.0),
            size: Vec3 {
                x: 30.0,
                y: 20.0,
                z: 6.0,
            },
            at: Vec2 { x: 0.0, y: 0.0 },
            cable_exit: Vec2 { x: 0.0, y: 0.0 },
            angle_deg: 0.0,
            recess_in_wedge: true,
            follow_underside: false,
            recess_in_floor: false,
            preset: None,
            placement: boardstudio_core::model::BatteryPlacement::Manual,
        })
    );
    assert_eq!(after.board_id, before.board_id);
    assert_eq!(after.method, before.method);
    assert_eq!(after.architecture, before.architecture);
    assert_eq!(after.plate_thickness, before.plate_thickness);
    assert_eq!(after.plate_to_pcb, before.plate_to_pcb);
    assert_eq!(after.bottom_thickness, before.bottom_thickness);
    assert_eq!(after.part_processes, before.part_processes);
    assert_eq!(after.closure_mounts, before.closure_mounts);
}

/// Ported from `removing_battery_preserves_all_non_battery_settings`.
#[test]
fn removing_a_battery_preserves_all_non_battery_settings() {
    let mut doc = document();
    doc.mechanical.as_mut().unwrap().battery = Some(MechanicalBattery {
        cable_width: None,
        size: Vec3 {
            x: 42.0,
            y: 18.0,
            z: 5.0,
        },
        at: Vec2 { x: 8.0, y: -3.0 },
        cable_exit: Vec2 { x: 40.0, y: -3.0 },
        angle_deg: 0.0,
        recess_in_wedge: true,
        follow_underside: false,
        recess_in_floor: false,
        preset: None,
        placement: boardstudio_core::model::BatteryPlacement::Manual,
    });
    let before = stored(&doc).clone();

    let changed = apply_change(
        &mut doc,
        MechanicalChange::Battery(BatteryChange::SetEnabled(false)),
    )
    .unwrap();

    assert_eq!(changed, vec!["board"]);
    let after = stored(&doc);
    assert!(after.battery.is_none());
    // Every user-authored non-battery setting survives; the effective read path may
    // materialize derived reads such as `battery_height()` or `stabilizers`.
    assert_eq!(after.board_id, before.board_id);
    assert_eq!(after.method, before.method);
    assert_eq!(after.architecture, before.architecture);
    assert_eq!(after.plate_thickness, before.plate_thickness);
    assert_eq!(after.plate_to_pcb, before.plate_to_pcb);
    assert_eq!(after.pcb_thickness, before.pcb_thickness);
    assert_eq!(after.bottom_thickness, before.bottom_thickness);
    assert_eq!(after.bottom_foam_thickness, before.bottom_foam_thickness);
    assert_eq!(after.wall_thickness, before.wall_thickness);
    assert_eq!(after.clearance, before.clearance);
    assert_eq!(after.profiles, before.profiles);
    assert_eq!(after.closure_mounts, before.closure_mounts);
}

/// Ported from `battery_fields_update_their_own_values_and_reject_missing_or_invalid_envelopes`.
#[test]
fn battery_dimensions_update_their_own_fields_and_reject_invalid_values() {
    let mut doc = document();
    doc.mechanical.as_mut().unwrap().battery = Some(MechanicalBattery {
        cable_width: None,
        size: Vec3 {
            x: 30.0,
            y: 20.0,
            z: 6.0,
        },
        at: Vec2 { x: 0.0, y: 0.0 },
        cable_exit: Vec2 { x: 0.0, y: 0.0 },
        angle_deg: 0.0,
        recess_in_wedge: true,
        follow_underside: false,
        recess_in_floor: false,
        preset: None,
        placement: boardstudio_core::model::BatteryPlacement::Manual,
    });
    // The 52-variant flat dimensions collapse into the typed variants:
    // size fields fold into one `SetSize`, position/exit into `SetPlacement`.
    let size = stored(&doc).battery.as_ref().unwrap().size;
    set(
        &mut doc,
        MechanicalChange::Battery(BatteryChange::SetSize(Vec3 {
            x: 31.0,
            y: 21.0,
            z: 7.0,
        })),
    );
    set(
        &mut doc,
        MechanicalChange::Battery(BatteryChange::SetCableWidth(2.5)),
    );
    set(
        &mut doc,
        MechanicalChange::Battery(BatteryChange::SetPlacement {
            at: Vec2 { x: -12.0, y: 13.0 },
            cable_exit: Vec2 { x: 30.0, y: -5.0 },
            angle_deg: None,
        }),
    );
    assert_eq!(
        stored(&doc).battery.as_ref().unwrap().size,
        Vec3 {
            x: 31.0,
            y: 21.0,
            z: 7.0,
        }
    );
    debug_assert!(size.x == 30.0);
    assert_eq!(
        stored(&doc).battery,
        Some(MechanicalBattery {
            cable_width: Some(2.5),
            size: Vec3 {
                x: 31.0,
                y: 21.0,
                z: 7.0,
            },
            at: Vec2 { x: -12.0, y: 13.0 },
            cable_exit: Vec2 { x: 30.0, y: -5.0 },
            angle_deg: 0.0,
            recess_in_wedge: true,
            follow_underside: false,
            recess_in_floor: false,
            preset: None,
            placement: boardstudio_core::model::BatteryPlacement::Manual,
        })
    );

    let before = stored(&doc).battery.clone();
    assert!(
        apply_change(
            &mut doc,
            MechanicalChange::Battery(BatteryChange::SetSize(Vec3 {
                x: 0.0,
                y: 21.0,
                z: 7.0,
            })),
        )
        .is_err(),
        "a non-positive envelope dimension is rejected"
    );
    assert_eq!(stored(&doc).battery, before);

    doc.mechanical.as_mut().unwrap().battery = None;
    assert!(
        apply_change(
            &mut doc,
            MechanicalChange::Battery(BatteryChange::SetSize(Vec3 {
                x: 1.0,
                y: 21.0,
                z: 7.0,
            })),
        )
        .unwrap_err()
        .contains("envelope")
    );
}

/// Ported from `wireless_transport_rejects_manual_battery_toggle`.
#[test]
fn wireless_transport_rejects_a_manual_battery_toggle() {
    let mut doc = document();
    doc.hardware = Some(HardwareConfiguration {
        topology: HardwareTopology::Unibody,
        transport: HardwareTransport::Wireless,
        instances: vec![],
        boards: vec![],
        pairs: vec![],
    });

    assert!(
        apply_change(
            &mut doc,
            MechanicalChange::Battery(BatteryChange::SetEnabled(true)),
        )
        .unwrap_err()
        .contains("Wireless")
    );
    assert!(stored(&doc).battery.is_none());
}

#[test]
fn battery_angle_edits_co_rotate_the_cable_exit_and_reject_out_of_range() {
    let mut doc = document();
    doc.mechanical.as_mut().unwrap().battery = Some(MechanicalBattery {
        cable_width: Some(2.0),
        size: Vec3 {
            x: 30.0,
            y: 20.0,
            z: 6.0,
        },
        at: Vec2 { x: 10.0, y: 5.0 },
        cable_exit: Vec2 { x: 22.0, y: 5.0 },
        angle_deg: 0.0,
        recess_in_wedge: true,
        follow_underside: false,
        recess_in_floor: false,
        preset: None,
        placement: boardstudio_core::model::BatteryPlacement::Manual,
    });
    let turned = set(
        &mut doc,
        MechanicalChange::Battery(BatteryChange::SetAngle(270.0)),
    )
    .battery
    .unwrap();
    assert_eq!(turned.angle_deg, -90.0);
    // The +12 mm x exit swings a quarter turn to -12 mm y about the cell origin.
    assert!(
        (turned.cable_exit.x - 10.0).abs() < 1e-9,
        "{:?}",
        turned.cable_exit
    );
    assert!(
        (turned.cable_exit.y + 7.0).abs() < 1e-9,
        "{:?}",
        turned.cable_exit
    );
    let wrapped = set(
        &mut doc,
        MechanicalChange::Battery(BatteryChange::SetAngle(360.0)),
    )
    .battery
    .unwrap();
    assert_eq!(wrapped.angle_deg, 0.0);
    assert!((wrapped.cable_exit.x - 22.0).abs() < 1e-9);
    assert!((wrapped.cable_exit.y - 5.0).abs() < 1e-9);

    let before = stored(&doc).battery.clone();
    for bad in [361.0, -361.0, f64::NAN, f64::INFINITY] {
        assert!(
            apply_change(
                &mut doc,
                MechanicalChange::Battery(BatteryChange::SetAngle(bad)),
            )
            .is_err(),
            "angle {bad} must be rejected"
        );
        assert_eq!(stored(&doc).battery, before);
    }
}

#[test]
fn closure_hardware_presets_drive_installation_threads_and_lengths_apply() {
    let mut doc = document();
    switch_to_gasket(&mut doc);

    // The 8 retired `SetClosure*` field setters now ride on `SetArchitecture`:
    // every hardware field is authored inside the gasket closure spec, and the
    // architecture validation rejects out-of-range values in the same commit.
    fn architecture_with(mutate: impl FnOnce(&mut InternalClosureHardware)) -> MechanicalChange {
        let mut hardware = CaseClosureSpec::default_screws()
            .screw_hardware()
            .expect("default screw hardware")
            .clone();
        mutate(&mut hardware);
        MechanicalChange::SetArchitecture(EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Plate,
            plate_mode: PlateMode::Plated,
            compression: GasketCompressionSpec::poron_default(),
            closure: CaseClosureSpec::Screws {
                hardware_id: None,
                hardware: Box::new(hardware),
            },
            tuning: GasketTuningSpec::default(),
            pad: GasketPadSpec::default(),
            two_piece: None,
        })
    }
    fn current(doc: &ProjectDoc) -> InternalClosureHardware {
        screw_hardware_of(stored(doc)).clone()
    }
    fn apply_hardware(
        doc: &mut ProjectDoc,
        mutate: impl FnOnce(&mut InternalClosureHardware),
    ) -> MechanicalConfiguration {
        // Sequential field edits mutate the currently stored hardware, as the
        // retired per-field setters did; building from the default each time
        // would lose previously applied fields (and the fixed-length clearing
        // that follows a screw-length change).
        let mut hardware = current(doc);
        mutate(&mut hardware);
        set(
            doc,
            MechanicalChange::SetArchitecture(EnclosureArchitecture::Gasket {
                style: GasketStyle::PoronStrip,
                carrier: GasketCarrier::Plate,
                plate_mode: PlateMode::Plated,
                compression: GasketCompressionSpec::poron_default(),
                closure: CaseClosureSpec::Screws {
                    hardware_id: None,
                    hardware: Box::new(hardware),
                },
                tuning: GasketTuningSpec::default(),
                pad: GasketPadSpec::default(),
                two_piece: None,
            }),
        )
    }

    apply_hardware(&mut doc, |hardware| hardware.drive = ScrewDrive::Torx);
    assert_eq!(screw_hardware_of(stored(&doc)).drive, ScrewDrive::Torx);

    apply_hardware(&mut doc, |hardware| {
        *hardware = hardware
            .clone()
            .with_insert_preset("m2-4")
            .expect("m2-4 insert preset is known");
    });
    let hardware = screw_hardware_of(stored(&doc));
    assert_eq!(hardware.id, "custom-m2-4");
    assert_eq!(hardware.thread, "M2 × 0.4");
    assert_eq!(hardware.thread_diameter, 2.0);
    assert_eq!(hardware.pitch, 0.4);
    assert_eq!(hardware.insert_length, 4.0);
    assert_eq!(hardware.insert_diameter, 3.2);
    assert!((hardware.seat_diameter - 2.8).abs() < 1e-9);
    assert!((hardware.seat_lead_diameter - 3.0).abs() < 1e-9);
    assert_eq!(hardware.seat_depth, 4.5);
    assert_eq!(hardware.engagement, 3.5);
    assert_eq!(hardware.hole_diameter, 2.2);
    assert_eq!(hardware.head_diameter, 4.0);
    assert_eq!(hardware.head_height, 1.0);
    let rejected = current(&doc);
    rejected
        .with_insert_preset("nope")
        .expect_err("an unknown preset is rejected");
    // The preset is gone from the vocabulary, so the equivalent invalid
    // architecture is an empty offered screw-length set.
    assert!(
        apply_change(
            &mut doc,
            architecture_with(|hardware| {
                hardware.screw_lengths = vec![];
            })
        )
        .is_err()
    );

    apply_hardware(&mut doc, |hardware| {
        hardware.installation = InsertInstallation::Tapped;
    });
    assert_eq!(
        screw_hardware_of(stored(&doc)).installation,
        InsertInstallation::Tapped
    );
    apply_hardware(&mut doc, |hardware| hardware.thread = "M3 × 0.5".into());
    assert_eq!(screw_hardware_of(stored(&doc)).thread, "M3 × 0.5");
    apply_hardware(&mut doc, |hardware| {
        hardware.head_profile = ScrewHeadProfile::Countersunk;
    });
    assert_eq!(
        screw_hardware_of(stored(&doc)).head_profile,
        ScrewHeadProfile::Countersunk
    );
    apply_hardware(&mut doc, |hardware| {
        hardware.length_datum = ScrewLengthDatum::Overall;
    });
    assert_eq!(
        screw_hardware_of(stored(&doc)).length_datum,
        ScrewLengthDatum::Overall
    );

    apply_hardware(&mut doc, |hardware| {
        hardware.screw_lengths = vec![9.0, 11.0];
    });
    assert_eq!(
        screw_hardware_of(stored(&doc)).screw_lengths,
        vec![9.0, 11.0]
    );
    apply_hardware(&mut doc, |hardware| hardware.fixed_length = Some(9.0));
    assert_eq!(screw_hardware_of(stored(&doc)).fixed_length, Some(9.0));
    apply_hardware(&mut doc, |hardware| {
        hardware.screw_lengths = vec![10.0, 12.0];
        hardware.fixed_length = Some(9.0);
    });
    assert_eq!(
        screw_hardware_of(stored(&doc)).fixed_length,
        None,
        "a length no longer offered clears the fixed choice"
    );
    assert!(
        apply_change(
            &mut doc,
            architecture_with(|hardware| {
                hardware.screw_lengths = vec![10.0, 12.0];
                hardware.fixed_length = Some(13.0);
            })
        )
        .is_err(),
        "a length outside the offered set is rejected"
    );
    assert!(
        apply_change(
            &mut doc,
            architecture_with(|hardware| {
                hardware.screw_lengths = vec![];
            })
        )
        .is_err()
    );
}

#[test]
fn critical_fits_and_hardware_apply_and_report_their_own_ids() {
    let mut doc = document();
    assert_eq!(
        apply_change(
            &mut doc,
            MechanicalChange::CriticalFit(CriticalFitChange::Add {
                part_id: "plate".into(),
            }),
        )
        .unwrap(),
        vec!["board", "case-critical-fit-1"]
    );
    let fit = &stored(&doc).critical_fits.as_ref().unwrap()[0];
    assert_eq!(fit.label, "Critical dimension");
    assert_eq!(fit.from, Vec2 { x: 0.0, y: 0.0 });
    assert_eq!(fit.to, Vec2 { x: 10.0, y: 0.0 });
    assert_eq!(fit.tolerance, "±0.2 mm");

    assert_eq!(
        set(
            &mut doc,
            MechanicalChange::CriticalFit(CriticalFitChange::SetLabel {
                fit_id: "case-critical-fit-1".into(),
                value: "Width".into(),
            }),
        )
        .critical_fits
        .as_ref()
        .unwrap()[0]
            .label,
        "Width"
    );
    assert_eq!(
        set(
            &mut doc,
            MechanicalChange::CriticalFit(CriticalFitChange::SetTo {
                fit_id: "case-critical-fit-1".into(),
                at: Vec2 { x: 15.0, y: 0.0 },
            }),
        )
        .critical_fits
        .as_ref()
        .unwrap()[0]
            .to
            .x,
        15.0
    );
    assert_eq!(
        apply_change(
            &mut doc,
            MechanicalChange::CriticalFit(CriticalFitChange::Remove {
                fit_id: "case-critical-fit-1".into(),
            }),
        )
        .unwrap(),
        vec!["board", "case-critical-fit-1"]
    );
    assert!(stored(&doc).critical_fits.as_ref().unwrap().is_empty());

    assert_eq!(
        apply_change(
            &mut doc,
            MechanicalChange::Hardware(HardwareChange::Add {
                part_id: "plate".into(),
                feature_id: "feature".into(),
            }),
        )
        .unwrap(),
        vec!["board", "case-mechanical-hardware-1"]
    );
    let entry = &stored(&doc).hardware.as_ref().unwrap()[0];
    assert_eq!(entry.designation, "Socket screw");
    assert_eq!(entry.thread, "M2 × 0.4");
    assert_eq!(entry.length, 6.0);
    assert_eq!(entry.quantity, 4);
    assert_eq!(
        apply_change(
            &mut doc,
            MechanicalChange::Hardware(HardwareChange::SetQuantity {
                hardware_id: "case-mechanical-hardware-1".into(),
                value: 6,
            }),
        )
        .unwrap(),
        vec!["board", "case-mechanical-hardware-1"]
    );
    assert_eq!(stored(&doc).hardware.as_ref().unwrap()[0].quantity, 6);
    assert_eq!(
        set(
            &mut doc,
            MechanicalChange::Hardware(HardwareChange::SetText {
                hardware_id: "case-mechanical-hardware-1".into(),
                field: MechanicalHardwareTextField::Designation,
                value: "M2 screw".into(),
            }),
        )
        .hardware
        .as_ref()
        .unwrap()[0]
            .designation,
        "M2 screw"
    );
    assert_eq!(
        apply_change(
            &mut doc,
            MechanicalChange::Hardware(HardwareChange::Remove {
                hardware_id: "case-mechanical-hardware-1".into(),
            }),
        )
        .unwrap(),
        vec!["board", "case-mechanical-hardware-1"]
    );
    assert!(stored(&doc).hardware.as_ref().unwrap().is_empty());
    assert!(
        apply_change(
            &mut doc,
            MechanicalChange::Hardware(HardwareChange::Remove {
                hardware_id: "missing".into(),
            }),
        )
        .is_err()
    );
}
