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
