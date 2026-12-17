//! Wave 2B-Prep production-bug regressions (BUG 1/2/3 + suspension suppression).
//!
//! These run against the public [`apply`](boardstudio_core_mechanical::mechanical::edit::apply)
//! path so they stay green while Lane 2B-1 ports the lib `#[cfg(test)]` modules
//! (which currently fail to compile on pre-collapse variant names).

use boardstudio_core_mechanical::mechanical::edit::apply;
use boardstudio_core_mechanical::model::{
    Board, CaseClosureSpec, EnclosureArchitecture, InsertInstallation, MechanicalBattery,
    MechanicalConfiguration, MechanicalGasketAnchor, Operation, OutlineFeature, Part,
    PartDefinition, PlateMethod, Pose2, ProjectDoc, Side, Vec2, Vec3,
};
use boardstudio_core_mechanical_base::test_support::board_target;
use boardstudio_model::mechanical::change::{
    BatteryChange, GasketSupportChange, MechanicalChange, MechanicalDimension, MechanicalEdit,
    MountChange,
};
use serde_json::json;

fn test_board() -> Board {
    Board {
        id: "board".into(),
        name: "board".into(),
        outline_ids: vec![],
        part_ids: vec![],
        net_ids: vec![],
        thickness: 1.6,
        traces: vec![],
        vias: vec![],
    }
}

fn battery_fixture() -> MechanicalBattery {
    serde_json::from_value(json!({
        "cableWidth": 4.0,
        "size": { "x": 30.0, "y": 20.0, "z": 5.0 },
        "at": { "x": 0.0, "y": 0.0 },
        "cableExit": { "x": 15.0, "y": 0.0 },
        "preset": "lp-302025"
    }))
    .expect("valid battery fixture")
}

fn configuration_with_battery() -> MechanicalConfiguration {
    let mut configuration: MechanicalConfiguration = serde_json::from_value(json!({
        "boardId": "board",
        "method": "printed",
        "architecture": {
            "kind": "rigid",
            "integratedPlateFrame": false,
            "bottomStyle": "shell",
            "middleFrame": false
        },
        "plateThickness": 1.5,
        "plateFoamThickness": 0.5,
        "pcbThickness": 1.6,
        "bottomFoamThickness": 0.4,
        "bottomThickness": 3.0,
        "plateToPcb": 3.5,
        "wallThickness": 2.0,
        "clearance": 0.3,
        "mounts": [],
        "closureMounts": [],
        "profiles": []
    }))
    .expect("valid configuration fixture");
    configuration.battery = Some(battery_fixture());
    configuration
}

fn battery_document() -> ProjectDoc {
    let mut document = ProjectDoc::empty("family", "family");
    document.boards.push(test_board());
    document.mechanical = Some(configuration_with_battery());
    document
}

fn apply_change(
    document: &mut ProjectDoc,
    change: MechanicalChange,
) -> Result<Vec<String>, String> {
    apply(
        document,
        &[],
        &MechanicalEdit {
            target: board_target(),
            change,
            mounting_hole: None,
        },
    )
}

fn stored_battery(document: &ProjectDoc) -> &MechanicalBattery {
    document
        .mechanical
        .as_ref()
        .expect("stored configuration")
        .battery
        .as_ref()
        .expect("stored battery")
}

#[test]
fn battery_set_size_applies_and_derives_height() {
    let mut document = battery_document();
    apply_change(
        &mut document,
        MechanicalChange::Battery(BatteryChange::SetSize(Vec3 {
            x: 40.0,
            y: 25.0,
            z: 6.0,
        })),
    )
    .expect("SetSize applies");
    let battery = stored_battery(&document);
    assert_eq!(
        battery.size,
        Vec3 {
            x: 40.0,
            y: 25.0,
            z: 6.0
        }
    );
    assert_eq!(battery.preset, None, "a resized cell becomes a custom size");
    assert_eq!(
        document
            .mechanical
            .as_ref()
            .expect("stored")
            .battery_height(),
        6.0,
        "derived height follows size.z"
    );

    let before = document.clone();
    let error = apply_change(
        &mut document,
        MechanicalChange::Battery(BatteryChange::SetSize(Vec3 {
            x: 0.05,
            y: 25.0,
            z: 6.0,
        })),
    )
    .expect_err("undersized cells are rejected");
    assert_eq!(
        error,
        "Battery dimensions and cable width must be at least 0.1 mm."
    );
    assert_eq!(
        document, before,
        "rejected edits leave the document untouched"
    );
}

#[test]
fn battery_set_cable_width_applies() {
    let mut document = battery_document();
    apply_change(
        &mut document,
        MechanicalChange::Battery(BatteryChange::SetCableWidth(6.0)),
    )
    .expect("SetCableWidth applies");
    assert_eq!(stored_battery(&document).cable_width, Some(6.0));

    let error = apply_change(
        &mut document,
        MechanicalChange::Battery(BatteryChange::SetCableWidth(0.0)),
    )
    .expect_err("zero cable width is rejected");
    assert_eq!(
        error,
        "Battery dimensions and cable width must be at least 0.1 mm."
    );
}

#[test]
fn battery_set_position_carries_cable_exit() {
    let mut document = battery_document();
    apply_change(
        &mut document,
        MechanicalChange::Battery(BatteryChange::SetPosition(Vec2 { x: 10.0, y: 5.0 })),
    )
    .expect("SetPosition applies");
    let battery = stored_battery(&document);
    assert_eq!(battery.at, Vec2 { x: 10.0, y: 5.0 });
    assert_eq!(
        battery.cable_exit,
        Vec2 { x: 25.0, y: 5.0 },
        "moving the cell carries its cable exit along"
    );

    let error = apply_change(
        &mut document,
        MechanicalChange::Battery(BatteryChange::SetPosition(Vec2 {
            x: f64::INFINITY,
            y: 0.0,
        })),
    )
    .expect_err("non-finite positions are rejected");
    assert_eq!(
        error,
        "Battery positions and cable exits must be finite and within ±1,000,000 mm."
    );
}

#[test]
fn battery_set_cable_exit_applies_without_moving_cell() {
    let mut document = battery_document();
    apply_change(
        &mut document,
        MechanicalChange::Battery(BatteryChange::SetCableExit(Vec2 { x: 3.0, y: 4.0 })),
    )
    .expect("SetCableExit applies");
    let battery = stored_battery(&document);
    assert_eq!(battery.cable_exit, Vec2 { x: 3.0, y: 4.0 });
    assert_eq!(battery.at, Vec2 { x: 0.0, y: 0.0 });
}

#[test]
fn battery_set_angle_rotates_cable_exit() {
    let mut document = battery_document();
    apply_change(
        &mut document,
        MechanicalChange::Battery(BatteryChange::SetAngle(90.0)),
    )
    .expect("SetAngle applies");
    let battery = stored_battery(&document);
    assert_eq!(battery.angle_deg, 90.0);
    assert!(
        (battery.cable_exit.x - 0.0).abs() < 1e-9 && (battery.cable_exit.y - 15.0).abs() < 1e-9,
        "rotating the cell carries its cable exit around the cell origin: {:?}",
        battery.cable_exit
    );

    apply_change(
        &mut document,
        MechanicalChange::Battery(BatteryChange::SetAngle(270.0)),
    )
    .expect("SetAngle 270 normalizes");
    let turned = stored_battery(&document);
    assert_eq!(turned.angle_deg, -90.0);
    assert!(
        turned.cable_exit.x.abs() < 1e-9 && (turned.cable_exit.y + 15.0).abs() < 1e-9,
        "{:?}",
        turned.cable_exit
    );

    apply_change(
        &mut document,
        MechanicalChange::Battery(BatteryChange::SetAngle(360.0)),
    )
    .expect("SetAngle 360 wraps to zero");
    let wrapped = stored_battery(&document);
    assert_eq!(wrapped.angle_deg, 0.0);
    assert!((wrapped.cable_exit.x - 15.0).abs() < 1e-9 && wrapped.cable_exit.y.abs() < 1e-9);

    let before = wrapped.clone();
    for bad in [361.0, -361.0, 400.0, f64::NAN, f64::INFINITY] {
        let error = apply_change(
            &mut document,
            MechanicalChange::Battery(BatteryChange::SetAngle(bad)),
        )
        .expect_err("out-of-range angles are rejected");
        assert_eq!(
            error,
            "Battery angle must be finite and between -360 and 360 degrees."
        );
        assert_eq!(stored_battery(&document), &before);
    }
}

#[test]
fn battery_field_edits_reach_the_battery_handler_without_an_envelope() {
    // Without `configure_battery` routing (or without a handler at all) these
    // fail with the edit-lifecycle fallback instead of the battery message.
    let changes = [
        BatteryChange::SetSize(Vec3 {
            x: 40.0,
            y: 25.0,
            z: 6.0,
        }),
        BatteryChange::SetCableWidth(6.0),
        BatteryChange::SetPosition(Vec2 { x: 1.0, y: 2.0 }),
        BatteryChange::SetCableExit(Vec2 { x: 3.0, y: 4.0 }),
        BatteryChange::SetAngle(90.0),
    ];
    for change in changes {
        let mut document = battery_document();
        document.mechanical.as_mut().expect("stored").battery = None;
        let error = apply_change(&mut document, MechanicalChange::Battery(change))
            .expect_err("a missing envelope is a battery error, not a lifecycle error");
        assert_eq!(
            error,
            "The battery envelope was removed before this field update."
        );
    }
}

fn gasket_with_installation(installation: InsertInstallation) -> EnclosureArchitecture {
    let mut architecture = EnclosureArchitecture::plate_tab_gasket_default();
    match &mut architecture {
        EnclosureArchitecture::Gasket {
            closure: CaseClosureSpec::Screws { hardware, .. },
            ..
        } => hardware.installation = installation,
        other => panic!("expected a screw-closure gasket, got {other:?}"),
    }
    architecture
}

fn stored_installation(document: &ProjectDoc) -> InsertInstallation {
    match &document
        .mechanical
        .as_ref()
        .expect("stored configuration")
        .architecture
    {
        EnclosureArchitecture::Gasket {
            closure: CaseClosureSpec::Screws { hardware, .. },
            ..
        } => hardware.installation.clone(),
        other => panic!("expected a screw-closure gasket, got {other:?}"),
    }
}

fn printed_gasket_document() -> ProjectDoc {
    let mut document = battery_document();
    let configuration = document.mechanical.as_mut().expect("stored");
    configuration.method = PlateMethod::Printed;
    configuration.architecture = gasket_with_installation(InsertInstallation::HeatSet);
    document
}

#[test]
fn tapped_installation_survives_an_unrelated_set_architecture() {
    // Printed top-case retainers reconcile to HeatSet, so without the BUG 2
    // gate every gasket SetArchitecture reverts an explicit Tapped choice.
    let mut document = printed_gasket_document();
    apply_change(
        &mut document,
        MechanicalChange::SetArchitecture(gasket_with_installation(InsertInstallation::Tapped)),
    )
    .expect("explicit Tapped choice applies");
    assert_eq!(stored_installation(&document), InsertInstallation::Tapped);

    let mut unrelated = gasket_with_installation(InsertInstallation::Tapped);
    match &mut unrelated {
        EnclosureArchitecture::Gasket { compression, .. } => {
            compression.downward_travel_mm = 0.3;
        }
        other => panic!("expected a gasket, got {other:?}"),
    }
    apply_change(&mut document, MechanicalChange::SetArchitecture(unrelated))
        .expect("unrelated architecture edit applies");
    assert_eq!(
        stored_installation(&document),
        InsertInstallation::Tapped,
        "an unrelated SetArchitecture must preserve the explicit installation choice"
    );
}

#[test]
fn installation_still_reconciles_when_the_method_changes() {
    // Guards the BUG 2 gate against over-narrowing: a real method change must
    // still reconcile the installation to the new top-case process.
    let mut document = printed_gasket_document();
    assert_eq!(stored_installation(&document), InsertInstallation::HeatSet);
    apply_change(&mut document, MechanicalChange::SetMethod(PlateMethod::Cnc))
        .expect("method change applies");
    assert_eq!(
        stored_installation(&document),
        InsertInstallation::Tapped,
        "CNC top-case retainers reconcile to Tapped"
    );
}

fn support_anchor(id: &str, length: Option<f64>, width: Option<f64>) -> MechanicalGasketAnchor {
    MechanicalGasketAnchor {
        length,
        width,
        placement: None,
        id: id.into(),
        region_id: "board".into(),
        outline_key: "key".into(),
        anchor: 0.25,
        unlinked: false,
    }
}

fn gasket_supports_document() -> ProjectDoc {
    let mut document = printed_gasket_document();
    document
        .mechanical
        .as_mut()
        .expect("stored")
        .gasket_supports = vec![support_anchor("board:0", Some(20.0), Some(3.0))];
    document
}

#[test]
fn gasket_set_length_rejects_non_standard_cut_lengths() {
    for length in [12.0, 25.0] {
        let mut document = gasket_supports_document();
        let before = document.clone();
        let error = apply_change(
            &mut document,
            MechanicalChange::GasketSupport(GasketSupportChange::SetLength {
                support_id: "board:0".into(),
                anchors: vec![support_anchor("board:0", Some(20.0), Some(3.0))],
                value: length,
            }),
        )
        .expect_err("non-standard cut lengths are rejected at edit time");
        assert_eq!(
            error,
            "Cut length must be at least 20 mm in 10 mm increments."
        );
        assert_eq!(
            document, before,
            "rejected edits leave the document untouched"
        );
    }

    let mut document = gasket_supports_document();
    apply_change(
        &mut document,
        MechanicalChange::GasketSupport(GasketSupportChange::SetLength {
            support_id: "board:0".into(),
            anchors: vec![support_anchor("board:0", Some(20.0), Some(3.0))],
            value: 30.0,
        }),
    )
    .expect("standard cut lengths apply");
    assert_eq!(
        document
            .mechanical
            .as_ref()
            .expect("stored")
            .gasket_supports[0]
            .length,
        Some(30.0)
    );
}

#[test]
fn gasket_set_placement_keeps_saved_non_standard_lengths() {
    // Position-only drags must keep already-saved (legacy/imported) lengths;
    // only the length edit itself enforces the standard.
    for length in [12.0, 25.0] {
        let mut document = gasket_supports_document();
        let mut moved = support_anchor("board:0", Some(length), Some(3.0));
        moved.anchor = 0.4;
        apply_change(
            &mut document,
            MechanicalChange::GasketSupport(GasketSupportChange::SetPlacement {
                support_id: "board:0".into(),
                anchors: vec![moved],
            }),
        )
        .unwrap_or_else(|error| panic!("{length} mm position-only drag: {error}"));
        let anchors = &document
            .mechanical
            .as_ref()
            .expect("stored")
            .gasket_supports;
        assert_eq!(anchors[0].anchor, 0.4);
        assert_eq!(anchors[0].length, Some(length), "the saved length survives");
    }
}

#[test]
fn gasket_set_width_rejects_narrow_pads() {
    let mut document = gasket_supports_document();
    let error = apply_change(
        &mut document,
        MechanicalChange::GasketSupport(GasketSupportChange::SetWidth {
            support_id: "board:0".into(),
            anchors: vec![support_anchor("board:0", Some(20.0), Some(3.0))],
            value: 0.4,
        }),
    )
    .expect_err("narrow pads are rejected");
    assert_eq!(error, "Pad width must be at least 0.5 mm.");

    apply_change(
        &mut document,
        MechanicalChange::GasketSupport(GasketSupportChange::SetWidth {
            support_id: "board:0".into(),
            anchors: vec![support_anchor("board:0", Some(20.0), Some(3.0))],
            value: 3.0,
        }),
    )
    .expect("standard pads apply");
}

fn auto_tray_document() -> ProjectDoc {
    let mut document = ProjectDoc::empty("family", "family");
    let mut board = test_board();
    board.outline_ids = vec!["outline".into()];
    document.boards.push(board);
    document.outline.push(OutlineFeature::Rect {
        anchor_part_id: None,
        id: "outline".into(),
        center: Vec2 { x: 0.0, y: 0.0 },
        size: Vec2 { x: 80.0, y: 60.0 },
        radius: 0.0,
        rotation: None,
        operation: Operation::Add,
    });
    document.parts.push(Part {
        anchor: None,
        id: "key".into(),
        definition_id: "mx".into(),
        reference: "key".into(),
        pose: Pose2 {
            at: Vec2 { x: 0.0, y: 0.0 },
            rotation: 0.0,
        },
        side: Side::Front,
        locked: None,
        keycap: None,
        outline: None,
        properties: None,
        generator_parameters: None,
    });
    document.boards[0].part_ids.push("key".into());
    let definition: PartDefinition = serde_json::from_value(json!({
        "id": "mx",
        "name": "mx",
        "kind": "switch",
        "courtyard": [],
        "pads": [],
        "generator": {
            "source": "ceoloide/switch_mx",
            "version": "1",
            "parameters": {}
        }
    }))
    .expect("valid switch definition");
    document.definitions.push(definition);
    document.mechanical = None;
    document
}

#[test]
fn suspension_set_mount_collection_stops_automatic_refill() {
    // Self-calibrating: an ordinary first edit on an Auto tray materializes
    // suggested suspension mounts, so an empty refill afterwards is suppression.
    let mut filled = auto_tray_document();
    apply_change(
        &mut filled,
        MechanicalChange::SetDimension {
            field: MechanicalDimension::WallThickness,
            value: 3.0,
        },
    )
    .expect("ordinary first edit applies");
    assert!(
        !filled
            .mechanical
            .as_ref()
            .expect("stored configuration")
            .mounts
            .is_empty(),
        "the fixture must auto-materialize suspension mounts"
    );

    // The live-interference commit path replaces the whole suspension
    // collection; an emptied collection must stay empty, not refill.
    let mut suppressed = auto_tray_document();
    apply_change(
        &mut suppressed,
        MechanicalChange::Mount(MountChange::SetSuspensionMounts(vec![])),
    )
    .expect("suspension collection replacement applies");
    assert!(
        suppressed
            .mechanical
            .as_ref()
            .expect("stored configuration")
            .mounts
            .is_empty(),
        "SetSuspensionMounts stops automatic mounts from refilling"
    );
}
