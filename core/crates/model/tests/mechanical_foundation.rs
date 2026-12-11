use boardstudio_model::model::{ManufacturingProcessProfile, PlateMethod, ProjectDoc};
use serde_json::{json, to_value};

#[test]
fn v9_mechanical_fields_default_and_keep_their_wire_shape() {
    let legacy = json!({
        "format": "boardstudio/v2", "formatVersion": 9,
        "id": "legacy", "name": "Legacy", "revision": 7,
        "parameters": {}, "definitions": [], "parts": [], "matrices": [],
        "nets": [], "outline": [], "boards": [],
        "materials": [], "assets": [],
        "hardware": {
            "instances": [{"id": "left", "name": "Left", "boardId": "main",
                "half": "left", "role": "central", "flipped": false}]
        },
        "mechanical": {
            "boardId": "main", "method": "printed", "mount": "tray",
            "plateThickness": 1.5, "plateFoamThickness": 0.0, "pcbThickness": 1.6,
            "bottomFoamThickness": 0.0, "batteryHeight": 0.0, "bottomThickness": 3.0,
            "plateToPcb": 3.5, "wallThickness": 2.0, "clearance": 0.4, "profiles": [],
            "partProcesses": [{"partId": "plate", "method": "printed", "material": "PLA",
                "thickness": 1.5, "constraintsVersion": "2026-09-24"}]
        }
    });
    let mut doc: ProjectDoc = serde_json::from_value(legacy.clone()).unwrap();
    assert_eq!(doc.format_version, 9);
    let configuration = doc.mechanical.as_ref().unwrap();
    let instance = &doc.hardware.as_ref().unwrap().instances[0];
    let process = &configuration.part_processes.as_ref().unwrap()[0];
    assert!(!doc.mechanical_disabled);
    assert!(!instance.mechanical_disabled);
    assert!(configuration.disabled_auto_ports.is_empty());
    assert_eq!(process.profile, None);
    assert_eq!(process.constraints_version, "2026-09-24");

    let original = to_value(&doc).unwrap();
    assert!(original.get("mechanical_disabled").is_none());
    assert!(
        original["hardware"]["instances"][0]
            .get("mechanicalDisabled")
            .is_none()
    );
    assert!(original["mechanical"].get("disabledAutoPorts").is_none());
    assert_eq!(
        original["mechanical"]["partProcesses"],
        legacy["mechanical"]["partProcesses"]
    );

    doc.mechanical_disabled = true;
    doc.hardware.as_mut().unwrap().instances[0].mechanical_disabled = true;
    let configuration = doc.mechanical.as_mut().unwrap();
    configuration.disabled_auto_ports.push("usb".into());
    configuration.part_processes.as_mut().unwrap()[0].profile =
        Some(ManufacturingProcessProfile::Jlc3dpFdm);
    let updated = to_value(doc.clone()).unwrap();
    assert_eq!(updated["mechanical_disabled"], true);
    assert_eq!(
        updated["hardware"]["instances"][0]["mechanicalDisabled"],
        true
    );
    assert_eq!(updated["mechanical"]["disabledAutoPorts"], json!(["usb"]));
    assert_eq!(
        updated["mechanical"]["partProcesses"][0]["profile"],
        "jlc3dp-fdm"
    );
    assert_eq!(serde_json::from_value::<ProjectDoc>(updated).unwrap(), doc);
}

#[test]
fn manufacturing_profiles_resolve_only_supported_method_material_pairs() {
    use ManufacturingProcessProfile::*;
    use PlateMethod::*;

    for (method, material, profile, wire) in [
        (Printed, " PLA ", Jlc3dpFdm, "jlc3dp-fdm"),
        (Printed, "SLA Resin", Jlc3dpSla, "jlc3dp-sla"),
        (Printed, "PA12", Jlc3dpMjfSls, "jlc3dp-mjf-sls"),
        (Cnc, "Aluminium", JlcCncMetal, "jlc-cnc-metal"),
        (Cnc, "ABS", JlcCncPlastic, "jlc-cnc-plastic"),
        (PcbFr4, "FR-4", JlcPcbFr4, "jlc-pcb-fr4"),
    ] {
        let resolved = ManufacturingProcessProfile::from_material(&method, material);
        assert_eq!(resolved, Some(profile));
        assert_eq!(profile.method(), method);
        assert_eq!(to_value(resolved).unwrap(), wire);
        assert_eq!(
            serde_json::from_value::<ManufacturingProcessProfile>(json!(wire)).unwrap(),
            profile
        );
    }
    for (method, material) in [(CutSheet, "Acrylic"), (Printed, "Aluminium"), (Cnc, "")] {
        assert_eq!(
            ManufacturingProcessProfile::from_material(&method, material),
            None
        );
    }
}

#[test]
fn a_battery_without_a_preset_loads_and_saves_without_the_key() {
    use boardstudio_model::model::MechanicalBattery;
    let stored = serde_json::json!({
        "size": { "x": 30.0, "y": 20.0, "z": 6.0 },
        "at": { "x": 0.0, "y": 0.0 },
        "cableExit": { "x": 0.0, "y": 0.0 }
    });
    let mut battery: MechanicalBattery =
        serde_json::from_value(stored.clone()).expect("a pre-preset battery loads");
    assert_eq!(battery.preset, None);
    assert_eq!(serde_json::to_value(&battery).expect("serializes"), stored);
    battery.preset = Some("503450".into());
    let saved = serde_json::to_value(&battery).expect("serializes");
    assert_eq!(saved["preset"], "503450");
    assert_eq!(
        serde_json::from_value::<MechanicalBattery>(saved).expect("round-trips"),
        battery
    );
}

#[test]
fn battery_angle_normalization_wraps_into_the_canonical_half_open_range() {
    use boardstudio_model::model::normalize_battery_angle_deg;

    let cases: [(f64, f64); 12] = [
        (0.0, 0.0),
        (-0.0, 0.0),
        (1e-12, 0.0),
        (-1e-12, 0.0),
        (-180.0, 180.0),
        (180.0, 180.0),
        (270.0, -90.0),
        (-270.0, 90.0),
        (360.0, 0.0),
        (-360.0, 0.0),
        (45.5, 45.5),
        (-179.5, -179.5),
    ];
    for (raw, expected) in cases {
        let normalized = normalize_battery_angle_deg(raw);
        assert_eq!(
            normalized.to_bits(),
            expected.to_bits(),
            "{raw} normalizes to {normalized}"
        );
    }
    // Non-finite inputs pass through for the caller to reject explicitly.
    assert!(normalize_battery_angle_deg(f64::NAN).is_nan());
    assert_eq!(normalize_battery_angle_deg(f64::INFINITY), f64::INFINITY);
    assert_eq!(
        normalize_battery_angle_deg(f64::NEG_INFINITY),
        f64::NEG_INFINITY
    );
}

#[test]
fn legacy_battery_json_defaults_yaw_and_wedge_recess_without_emitting_them() {
    use boardstudio_model::model::MechanicalBattery;

    let legacy = json!({
        "size": { "x": 30.0, "y": 20.0, "z": 6.0 },
        "at": { "x": 1.0, "y": 2.0 },
        "cableExit": { "x": 3.0, "y": 2.0 }
    });
    let battery: MechanicalBattery =
        serde_json::from_value(legacy.clone()).expect("a legacy v9 battery loads");
    assert_eq!(battery.angle_deg, 0.0);
    assert!(battery.recess_in_wedge);
    let saved = to_value(&battery).expect("serializes");
    assert_eq!(saved, legacy);
    assert!(saved.get("angleDeg").is_none());
    assert!(saved.get("recessInWedge").is_none());
}

#[test]
fn non_default_battery_yaw_and_wedge_recess_round_trip() {
    use boardstudio_model::model::MechanicalBattery;

    let stored = json!({
        "size": { "x": 30.0, "y": 20.0, "z": 6.0 },
        "at": { "x": 0.0, "y": 0.0 },
        "cableExit": { "x": 0.0, "y": 0.0 }
    });
    let mut battery: MechanicalBattery =
        serde_json::from_value(stored).expect("a legacy battery loads");
    battery.angle_deg = 45.0;
    battery.recess_in_wedge = false;
    let saved = to_value(&battery).expect("serializes");
    assert_eq!(saved["angleDeg"], json!(45.0));
    assert_eq!(saved["recessInWedge"], json!(false));
    assert_eq!(
        serde_json::from_value::<MechanicalBattery>(saved).expect("round-trips"),
        battery
    );
}

#[test]
fn battery_placement_without_a_yaw_keeps_the_optional_angle_none() {
    use boardstudio_model::mechanical::change::MechanicalChange;
    use boardstudio_model::model::Vec2;

    let change: MechanicalChange = serde_json::from_value(json!({
        "set-battery-placement": {
            "at": { "x": 1.0, "y": 2.0 },
            "cable_exit": { "x": 3.0, "y": 4.0 }
        }
    }))
    .expect("a placement without an angle loads");
    match change {
        MechanicalChange::SetBatteryPlacement { angle_deg, .. } => {
            assert_eq!(angle_deg, None);
        }
        other => panic!("unexpected change {other:?}"),
    }
    // A placement that never carries a yaw keeps the legacy two-field wire shape.
    let legacy = to_value(MechanicalChange::SetBatteryPlacement {
        at: Vec2 { x: 1.0, y: 2.0 },
        cable_exit: Vec2 { x: 3.0, y: 4.0 },
        angle_deg: None,
    })
    .expect("serializes");
    assert!(legacy["set-battery-placement"].get("angle_deg").is_none());
    let turned = to_value(MechanicalChange::SetBatteryPlacement {
        at: Vec2 { x: 1.0, y: 2.0 },
        cable_exit: Vec2 { x: 3.0, y: 4.0 },
        angle_deg: Some(-90.0),
    })
    .expect("serializes");
    assert_eq!(turned["set-battery-placement"]["angle_deg"], json!(-90.0));
}

#[test]
fn battery_pocket_feature_semantic_uses_kebab_case_wire_name() {
    use boardstudio_model::model::FeatureSemantic;

    // Pinned across `boardstudio-contracts`, `core`, and `cad` serialized `CaseAssemblyIR`.
    let semantic = FeatureSemantic::BatteryPocket;
    assert_eq!(
        to_value(semantic).expect("serializes"),
        json!("battery-pocket")
    );
    assert_eq!(
        serde_json::from_value::<FeatureSemantic>(json!("battery-pocket")).expect("round-trips"),
        semantic
    );
}
