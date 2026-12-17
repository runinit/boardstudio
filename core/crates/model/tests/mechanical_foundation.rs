use boardstudio_model::document_format::CURRENT_VERSION;
use boardstudio_model::model::{ManufacturingProcessProfile, PlateMethod, ProjectDoc};
use serde_json::{json, to_value};

#[test]
fn v10_mechanical_fields_default_and_keep_their_wire_shape() {
    let legacy = json!({
        "format": "boardstudio/v2", "formatVersion": CURRENT_VERSION,
        "id": "legacy", "name": "Legacy", "revision": 7,
        "parameters": {}, "definitions": [], "parts": [], "matrices": [],
        "nets": [], "outline": [], "boards": [],
        "materials": [], "assets": [],
        "hardware": {
            "instances": [{"id": "left", "name": "Left", "boardId": "main",
                "half": "left", "role": "central", "flipped": false}]
        },
        "mechanical": {
            "boardId": "main", "method": "printed",
            "architecture": {"kind": "tray", "profile": "recessed"},
            "plateThickness": 1.5, "plateFoamThickness": 0.0, "pcbThickness": 1.6,
            "bottomFoamThickness": 0.0, "bottomThickness": 3.0,
            "plateToPcb": 3.5, "wallThickness": 2.0, "clearance": 0.4, "profiles": [],
            "mounts": [],
            "partProcesses": [{"partId": "plate", "method": "printed", "material": "PLA",
                "thickness": 1.5, "constraintsVersion": "2026-11-jlc-v1"}]
        }
    });
    let mut doc: ProjectDoc = serde_json::from_value(legacy.clone()).unwrap();
    assert_eq!(doc.format_version, CURRENT_VERSION);
    let configuration = doc.mechanical.as_ref().unwrap();
    let instance = &doc.hardware.as_ref().unwrap().instances[0];
    let process = &configuration.part_processes.as_ref().unwrap()[0];
    assert!(!doc.mechanical_disabled);
    assert!(!instance.mechanical_disabled);
    assert!(configuration.disabled_auto_ports.is_empty());
    assert_eq!(process.profile, None);
    assert_eq!(process.constraints_version, "2026-11-jlc-v1");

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
    use boardstudio_model::mechanical::change::{BatteryChange, MechanicalChange};
    use boardstudio_model::model::Vec2;

    let change: MechanicalChange = serde_json::from_value(json!({
        "battery": {
            "set-placement": {
                "at": { "x": 1.0, "y": 2.0 },
                "cableExit": { "x": 3.0, "y": 4.0 }
            }
        }
    }))
    .expect("a placement without an angle loads");
    match change {
        MechanicalChange::Battery(BatteryChange::SetPlacement { angle_deg, .. }) => {
            assert_eq!(angle_deg, None);
        }
        other => panic!("unexpected change {other:?}"),
    }
    // A placement that never carries a yaw keeps the optional angle none.
    let legacy = to_value(MechanicalChange::Battery(BatteryChange::SetPlacement {
        at: Vec2 { x: 1.0, y: 2.0 },
        cable_exit: Vec2 { x: 3.0, y: 4.0 },
        angle_deg: None,
    }))
    .expect("serializes");
    assert!(legacy["battery"]["set-placement"].get("angleDeg").is_none());
    let turned = to_value(MechanicalChange::Battery(BatteryChange::SetPlacement {
        at: Vec2 { x: 1.0, y: 2.0 },
        cable_exit: Vec2 { x: 3.0, y: 4.0 },
        angle_deg: Some(-90.0),
    }))
    .expect("serializes");
    assert_eq!(turned["battery"]["set-placement"]["angleDeg"], json!(-90.0));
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

fn empty_assembly() -> boardstudio_model::model::MechanicalAssembly {
    use boardstudio_model::model::{CaseAssemblyIR, MechanicalAssembly};

    MechanicalAssembly {
        enclosure_height_mm: None,
        enclosure_z_span: None,
        finding_markers: vec![],
        modules: vec![],
        generated_materials: vec![],
        gasket_supports: vec![],
        gasket_tracks: vec![],
        closure_sites: vec![],
        magnetic_rails: vec![],
        generated_hardware: vec![],
        pcb_reference: None,
        suggested_mounts: vec![],
        suggested_suspension_mounts: vec![],
        nominal_plate_contours: vec![],
        revision: 7,
        plate_contours: vec![],
        case: CaseAssemblyIR {
            revision: 7,
            bodies: vec![],
        },
        stack: vec![],
        part_descriptors: vec![],
        dfm_quick_fixes: vec![],
        pcb_mount_requirements: vec![],
        battery: None,
        battery_pose: None,
        diagnostics: vec![],
        generation_blocked: false,
        live_placement: None,
    }
}

#[test]
fn v9_tenting_and_battery_pose_fields_default_and_keep_their_wire_shape() {
    use boardstudio_model::model::{
        ExteriorProfileSpec, MechanicalAssembly, MechanicalBattery, Pose3,
    };

    // ExteriorProfileSpec omits a default tenting angle and round-trips a non-default.
    let profile: ExteriorProfileSpec = serde_json::from_value(json!({
        "typingAngleDeg": 6.0,
        "topChamferMm": 0.0,
        "bottomChamferMm": 0.0
    }))
    .expect("canonical exterior profile loads");
    assert_eq!(profile.tenting_angle_deg, 0.0);
    let encoded = to_value(&profile).expect("serializes");
    assert!(encoded.get("tentingAngleDeg").is_none());
    let mut profile = profile;
    profile.tenting_angle_deg = -10.5;
    let encoded = to_value(&profile).expect("serializes");
    assert_eq!(encoded["tentingAngleDeg"], json!(-10.5));
    assert_eq!(
        serde_json::from_value::<ExteriorProfileSpec>(encoded).expect("round-trips"),
        profile
    );

    // MechanicalBattery defaults follow_underside to false and omits it.
    let battery: MechanicalBattery = serde_json::from_value(json!({
        "size": { "x": 30.0, "y": 20.0, "z": 6.0 },
        "at": { "x": 0.0, "y": 0.0 },
        "cableExit": { "x": 0.0, "y": 0.0 }
    }))
    .expect("a v9 battery loads");
    assert!(!battery.follow_underside);
    let encoded = to_value(&battery).expect("serializes");
    assert!(encoded.get("followUnderside").is_none());
    let mut battery = battery;
    battery.follow_underside = true;
    let encoded = to_value(&battery).expect("serializes");
    assert_eq!(encoded["followUnderside"], json!(true));
    assert_eq!(
        serde_json::from_value::<MechanicalBattery>(encoded).expect("round-trips"),
        battery
    );

    // MechanicalAssembly defaults battery_pose to None and omits it.
    let assembly = empty_assembly();
    assert_eq!(assembly.battery_pose, None);
    let encoded = to_value(&assembly).expect("serializes");
    assert!(encoded.get("batteryPose").is_none());
    let mut assembly = assembly;
    assembly.battery_pose = Some(Pose3::translation(1.0, 2.0, 3.0));
    let encoded = to_value(&assembly).expect("serializes");
    assert_eq!(
        encoded["batteryPose"],
        to_value(Pose3::translation(1.0, 2.0, 3.0)).expect("serializes")
    );
    assert_eq!(
        serde_json::from_value::<MechanicalAssembly>(encoded).expect("round-trips"),
        assembly
    );
}

#[test]
fn tenting_angle_validation_accepts_the_inclusive_range_and_rejects_outside() {
    use boardstudio_model::model::ExteriorProfileSpec;

    let mut profile = ExteriorProfileSpec::default();
    for ok in [-20.0, 0.0, 20.0] {
        profile.tenting_angle_deg = ok;
        profile
            .validate()
            .expect("in-range tenting angle validates");
    }
    for bad in [-20.1, 20.1, f64::NAN, f64::INFINITY] {
        profile.tenting_angle_deg = bad;
        let error = profile.validate().unwrap_err();
        assert!(
            error.contains("Tenting angle"),
            "{bad}: unexpected error {error}"
        );
    }
}

#[test]
fn battery_follow_underside_change_round_trips() {
    use boardstudio_model::mechanical::change::{BatteryChange, MechanicalChange};

    for value in [true, false] {
        let change = MechanicalChange::Battery(BatteryChange::SetFollowUnderside(value));
        let encoded = to_value(&change).expect("serializes");
        assert_eq!(encoded["battery"]["set-follow-underside"], json!(value));
        assert_eq!(
            serde_json::from_value::<MechanicalChange>(encoded).expect("round-trips"),
            change
        );
    }
}

#[test]
fn mechanical_part_profile_and_live_keepout_purpose_round_trip() {
    use boardstudio_model::model::{
        LiveKeepout, LiveKeepoutKind, MechanicalPartProfile, ObstaclePurpose,
        UnknownObstacleReason, Vec2,
    };

    let minimal: MechanicalPartProfile = serde_json::from_value(json!({
        "definitionId": "resistor-0603",
        "source": "Parts library",
        "cutouts": [],
        "plateToPcb": 0.0
    }))
    .expect("minimal profile loads");
    assert_eq!(minimal.underside_purpose, None);
    let encoded_min = to_value(&minimal).expect("serializes");
    assert!(encoded_min.get("undersidePurpose").is_none());

    for purpose in [
        ObstaclePurpose::Stackable,
        ObstaclePurpose::Protected,
        ObstaclePurpose::Unknown(UnknownObstacleReason::MissingGeometry),
        ObstaclePurpose::Unknown(UnknownObstacleReason::AmbiguousPurpose),
        ObstaclePurpose::Unknown(UnknownObstacleReason::UnverifiedAccess),
    ] {
        let mut with_purpose = minimal.clone();
        with_purpose.underside_purpose = Some(purpose);
        let encoded = to_value(&with_purpose).expect("serializes");
        assert_eq!(
            serde_json::from_value::<MechanicalPartProfile>(encoded).expect("round-trips"),
            with_purpose
        );
    }

    let canonical_keepout = json!({
        "owner": "u1",
        "kind": "component",
        "purpose": {"kind": "protected"},
        "points": [{"x": 0.0, "y": 0.0}, {"x": 2.0, "y": 0.0}, {"x": 2.0, "y": 2.0}],
        "bounds": [{"x": 0.0, "y": 0.0}, {"x": 2.0, "y": 2.0}],
        "zRange": [-3.0, -1.6],
        "courtyardOnly": false
    });
    for missing in ["purpose", "courtyardOnly"] {
        let mut candidate = canonical_keepout.clone();
        candidate.as_object_mut().unwrap().remove(missing);
        let err = serde_json::from_value::<LiveKeepout>(candidate)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains(missing),
            "expected missing field `{missing}` for LiveKeepout, got: {err}"
        );
    }

    let canonical_process = json!({
        "partId": "plate",
        "method": "printed",
        "material": "PLA",
        "constraintsVersion": "2026-11-jlc-v1"
    });
    for missing in ["method", "material", "constraintsVersion"] {
        let mut candidate = canonical_process.clone();
        candidate.as_object_mut().unwrap().remove(missing);
        let err =
            serde_json::from_value::<boardstudio_model::model::MechanicalPartProcess>(candidate)
                .unwrap_err()
                .to_string();
        assert!(
            err.contains(missing),
            "expected missing field `{missing}` for MechanicalPartProcess, got: {err}"
        );
    }
    let mut keepout: LiveKeepout =
        serde_json::from_value(canonical_keepout).expect("canonical keepout loads");
    assert_eq!(keepout.kind, LiveKeepoutKind::Component);
    assert_eq!(keepout.purpose, ObstaclePurpose::Protected);
    keepout.purpose = ObstaclePurpose::Stackable;
    let encoded = to_value(&keepout).expect("serializes");
    assert_eq!(
        serde_json::from_value::<LiveKeepout>(encoded).expect("round-trips"),
        keepout
    );
    let _ = Vec2 { x: 0.0, y: 0.0 };
}

#[test]
fn exterior_profile_max_height_mm_round_trips_and_validates() {
    use boardstudio_model::model::ExteriorProfileSpec;

    let default_profile = ExteriorProfileSpec::default();
    assert!(default_profile.is_default());
    let encoded_default = to_value(&default_profile).expect("serializes");
    assert!(encoded_default.get("maxHeightMm").is_none());

    let capped = ExteriorProfileSpec {
        max_height_mm: Some(18.5),
        ..ExteriorProfileSpec::default()
    };
    assert!(!capped.is_default());
    capped.validate().expect("positive finite cap validates");
    let encoded_capped = to_value(&capped).expect("serializes");
    assert_eq!(encoded_capped["maxHeightMm"], json!(18.5));
    assert_eq!(
        serde_json::from_value::<ExteriorProfileSpec>(encoded_capped).expect("round-trips"),
        capped
    );

    for invalid in [0.0, -5.0, f64::NAN, f64::INFINITY] {
        let bad = ExteriorProfileSpec {
            max_height_mm: Some(invalid),
            ..ExteriorProfileSpec::default()
        };
        let err = bad.validate().expect_err("invalid max_height_mm rejected");
        assert!(err.contains("Maximum enclosure height"), "{err}");
    }
}

#[test]
fn v10_battery_recess_in_floor_defaults_false_omits_when_false_and_round_trips() {
    use boardstudio_model::model::MechanicalBattery;

    let legacy: MechanicalBattery = serde_json::from_value(json!({
        "size": { "x": 30.0, "y": 20.0, "z": 6.0 },
        "at": { "x": 0.0, "y": 0.0 },
        "cableExit": { "x": 15.0, "y": 0.0 }
    }))
    .expect("v10 battery without recessInFloor loads");
    assert!(!legacy.recess_in_floor);
    let encoded_default = to_value(&legacy).expect("serializes");
    assert!(
        encoded_default.get("recessInFloor").is_none(),
        "recessInFloor must be omitted when false: {encoded_default}"
    );

    let mut enabled = legacy;
    enabled.recess_in_floor = true;
    let encoded_enabled = to_value(&enabled).expect("serializes");
    assert_eq!(encoded_enabled["recessInFloor"], json!(true));
    assert_eq!(
        serde_json::from_value::<MechanicalBattery>(encoded_enabled).expect("round-trips"),
        enabled
    );
}
