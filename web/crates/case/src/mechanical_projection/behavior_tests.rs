use super::*;
use boardstudio_model::model::Pose3;

fn configuration() -> MechanicalConfiguration {
    serde_json::from_value(serde_json::json!({
        "boardId": "board", "method": "printed",
        "architecture": {
            "kind": "rigid", "integratedPlateFrame": false,
            "bottomStyle": "sheet", "middleFrame": true
        },
        "plateThickness": 1.5, "plateFoamThickness": 3.0,
        "pcbThickness": 1.6, "bottomFoamThickness": 0.0, "bottomThickness": 3.0,
        "plateToPcb": 3.5, "wallThickness": 2.0, "clearance": 0.3,
        "mounts": [], "closureMounts": [], "profiles": []
    }))
    .expect("configuration parses")
}

fn field(field: MechanicalDimension, label: &str, value: f64) -> PartFieldDescriptor {
    PartFieldDescriptor {
        field,
        label: label.into(),
        value,
        min: 0.0,
        max: None,
        step: 0.1,
        unit: "mm".into(),
    }
}

fn descriptor(
    id: &str,
    label: &str,
    role: BodyRole,
    z_min: f64,
    z_max: f64,
    thickness: f64,
) -> PartDescriptor {
    PartDescriptor {
        id: id.into(),
        label: label.into(),
        role,
        z_min,
        z_max,
        thickness,
        pose: Pose3::IDENTITY,
        process_configurable: true,
        preset_configurable: !role.is_soft_element(),
        thickness_configurable: true,
        editable_fields: vec![field(MechanicalDimension::PlateThickness, label, thickness)],
    }
}

fn assembly_with(stack: serde_json::Value, descriptors: Vec<PartDescriptor>) -> MechanicalAssembly {
    let mut assembly: MechanicalAssembly = serde_json::from_value(serde_json::json!({
        "revision": 1, "case": { "revision": 1, "bodies": [] },
        "stack": stack,
        "gasketSupports": [], "gasketTracks": [], "generatedHardware": [],
        "suggestedMounts": [], "nominalPlateContours": [], "plateContours": [],
        "diagnostics": [], "generationBlocked": false
    }))
    .expect("assembly parses");
    assembly.part_descriptors = descriptors;
    assembly
}

#[test]
fn visible_layers_carry_descriptor_roles_fields_and_flags_in_z_order() {
    let mut top = descriptor("top-case", "Top case", BodyRole::TopCase, 5.0, 12.0, 2.0);
    top.editable_fields = vec![
        field(MechanicalDimension::WallThickness, "Wall thickness", 2.0),
        field(MechanicalDimension::Clearance, "Clearance", 0.3),
    ];
    let mid = descriptor("mid-1", "Sandwich mid", BodyRole::MidLayer, 0.5, 2.5, 2.0);
    let mut weight = descriptor(
        "weight-1",
        "Brass weight",
        BodyRole::Weight,
        -8.0,
        -5.0,
        3.0,
    );
    weight.preset_configurable = false;
    weight.thickness_configurable = false;
    let plate = descriptor("plate", "Plate", BodyRole::Plate, 3.5, 5.0, 1.5);
    let assembly = assembly_with(
        serde_json::json!([
            {"id": "plate", "z": 3.5, "thickness": 1.5},
            {"id": "pcb", "z": -1.6, "thickness": 1.6},
            {"id": "battery", "z": -6.0, "thickness": 2.0},
        ]),
        vec![weight, mid, plate, top],
    );
    let rows = visible_mechanical_layers(&assembly);
    let ids: Vec<_> = rows.iter().map(|row| row.id.as_str()).collect();
    assert_eq!(
        ids,
        ["top-case", "plate", "mid-1", "pcb", "battery", "weight-1"]
    );

    let row = |id: &str| rows.iter().find(|row| row.id == id).unwrap();
    let top_row = row("top-case");
    assert_eq!(top_row.role, Some(BodyRole::TopCase));
    assert_eq!(
        top_row
            .editable_fields
            .iter()
            .map(|field| (field.field, field.label.as_str(), field.value))
            .collect::<Vec<_>>(),
        [
            (MechanicalDimension::WallThickness, "Wall thickness", 2.0),
            (MechanicalDimension::Clearance, "Clearance", 0.3),
        ]
    );
    // Descriptor rows win over stack entries with the same id.
    let plate_row = row("plate");
    assert_eq!(plate_row.label.as_str(), "Plate");
    assert_eq!(plate_row.role, Some(BodyRole::Plate));
    assert_eq!(plate_row.editable_fields.len(), 1);
    assert!(plate_row.process_configurable && plate_row.preset_configurable);

    let weight_row = row("weight-1");
    assert_eq!(weight_row.role, Some(BodyRole::Weight));
    assert!(!weight_row.preset_configurable && !weight_row.thickness_configurable);

    let pcb_row = row("pcb");
    assert_eq!(pcb_row.label.as_str(), "PCB");
    assert_eq!(pcb_row.role, None);
    assert_eq!(
        pcb_row
            .editable_fields
            .iter()
            .map(|field| (field.field, field.value))
            .collect::<Vec<_>>(),
        [(MechanicalDimension::PcbThickness, 1.6)]
    );
    let battery_row = row("battery");
    assert_eq!(battery_row.label.as_str(), "Battery");
    assert_eq!(battery_row.role, None);
    assert!(battery_row.editable_fields.is_empty());
}

#[test]
fn stackup_preview_rows_sort_by_z_max_with_pcb_at_its_true_position() {
    let mut zero_foam = descriptor("plate-foam", "Plate foam", BodyRole::Foam, 0.0, 0.0, 0.0);
    zero_foam.editable_fields.clear();
    let rows = stackup_preview_rows_with_stack(
        &[
            descriptor(
                "weight-1",
                "Brass weight",
                BodyRole::Weight,
                -8.0,
                -5.0,
                3.0,
            ),
            descriptor("layer-1", "Sandwich 1", BodyRole::MidLayer, 0.5, 1.5, 1.0),
            descriptor("layer-2", "Sandwich 2", BodyRole::MidLayer, 1.5, 2.5, 1.0),
            descriptor("top-case", "Top case", BodyRole::TopCase, 5.0, 12.0, 2.0),
            zero_foam,
        ],
        &[],
        1.6,
    );
    let ids: Vec<_> = rows.iter().map(|row| row.id.as_str()).collect();
    assert_eq!(ids, ["top-case", "layer-2", "layer-1", "pcb", "weight-1"]);
    let pcb = rows.iter().find(|row| row.id == "pcb").unwrap();
    assert_eq!((pcb.thickness, pcb.z_max, pcb.role), (1.6, 0.0, None));
    let slugs: Vec<_> = rows.iter().map(|row| body_role_slug(row.role)).collect();
    assert_eq!(
        slugs,
        ["top-case", "mid-layer", "mid-layer", "pcb", "weight"]
    );
}

#[test]
fn process_targets_derive_arbitrary_descriptor_parts() {
    let mut c = configuration();
    c.part_processes = Some(vec![
        boardstudio_core_mechanical::mechanical::default_layer_process(
            "weight-1",
            boardstudio_model::model::PlateMethod::Cnc,
            3.0,
        ),
    ]);
    let mut foam = descriptor("plate-foam", "Plate foam", BodyRole::Foam, 0.0, 3.0, 3.0);
    foam.preset_configurable = false;
    let mut gasket = descriptor(
        "gasket-element",
        "Gasket",
        BodyRole::GasketElement,
        0.0,
        1.0,
        1.0,
    );
    gasket.process_configurable = false;
    let assembly = assembly_with(
        serde_json::json!([]),
        vec![
            descriptor("plate", "Plate", BodyRole::Plate, 3.5, 5.0, 1.5),
            foam,
            descriptor(
                "weight-1",
                "Brass weight",
                BodyRole::Weight,
                -8.0,
                -5.0,
                3.0,
            ),
            descriptor(
                "side-left",
                "Side panel",
                BodyRole::SidePanel,
                -5.0,
                5.0,
                2.0,
            ),
            gasket,
        ],
    );
    let targets = process_targets(&c, Some(&assembly));
    let ids: Vec<_> = targets
        .iter()
        .map(|target| target.part_id.as_str())
        .collect();
    assert_eq!(
        ids,
        [
            "plate",
            "plate-foam",
            "weight-1",
            "side-left",
            "bottom-foam"
        ]
    );

    let target = |id: &str| targets.iter().find(|target| target.part_id == id).unwrap();
    let foam_target = target("plate-foam");
    assert_eq!(foam_target.role, BodyRole::Foam);
    assert!(!foam_target.preset_configurable && foam_target.thickness_configurable);
    let weight_target = target("weight-1");
    assert_eq!(weight_target.name.as_str(), "Brass weight");
    assert_eq!(weight_target.role, BodyRole::Weight);
    assert_eq!(weight_target.default_thickness, 3.0);
    assert!(weight_target.process.is_some());
    assert!(target("plate").process.is_none());
    assert_eq!(target("side-left").role, BodyRole::SidePanel);
}

#[test]
fn process_targets_fall_back_to_configuration_roles_before_resolution() {
    let c = configuration();
    let targets = process_targets(&c, None);
    let ids: Vec<_> = targets
        .iter()
        .map(|target| target.part_id.as_str())
        .collect();
    assert_eq!(
        ids,
        [
            "plate",
            "plate-foam",
            "bottom-foam",
            "bottom",
            "middle-frame"
        ]
    );
    let target = |id: &str| targets.iter().find(|target| target.part_id == id).unwrap();
    let foam_target = target("plate-foam");
    assert_eq!(foam_target.role, BodyRole::Foam);
    assert!(!foam_target.preset_configurable && foam_target.thickness_configurable);
    let frame_target = target("middle-frame");
    assert_eq!(frame_target.role, BodyRole::MidLayer);
    assert!(frame_target.preset_configurable && !frame_target.thickness_configurable);

    let mut gasket = configuration();
    gasket.architecture = EnclosureArchitecture::plate_tab_gasket_default();
    let top = process_targets(&gasket, None)
        .into_iter()
        .find(|target| target.part_id == "top-case")
        .unwrap();
    assert_eq!(
        (top.name.as_str(), top.role),
        ("Top case", BodyRole::TopCase)
    );
    assert!(top.preset_configurable && !top.thickness_configurable);
}

#[test]
fn quick_fixes_filter_to_their_finding_in_emission_order() {
    use MechanicalDimension as D;
    let fixes = vec![
        DfmQuickFix {
            finding_id: "mechanical:dfm:wall:bottom".into(),
            part_id: "bottom".into(),
            field: D::WallThickness,
            value: 1.2,
            label: "Set wall thickness to 1.20 mm".into(),
        },
        DfmQuickFix {
            finding_id: "mechanical:dfm:floor:bottom".into(),
            part_id: "bottom".into(),
            field: D::BottomThickness,
            value: 2.0,
            label: "Set thickness to 2.00 mm".into(),
        },
        DfmQuickFix {
            finding_id: "mechanical:dfm:wall:bottom".into(),
            part_id: "bottom".into(),
            field: D::WallThickness,
            value: 1.4,
            label: "Set wall thickness to 1.40 mm".into(),
        },
    ];
    let matched: Vec<_> =
        dfm_quick_fixes_for_finding(&fixes, "mechanical:dfm:wall:bottom").collect();
    assert_eq!(
        matched
            .iter()
            .map(|fix| (fix.field, fix.value))
            .collect::<Vec<_>>(),
        [(D::WallThickness, 1.2), (D::WallThickness, 1.4)]
    );
    assert_eq!(matched[0].label.as_str(), "Set wall thickness to 1.20 mm");
    assert!(
        dfm_quick_fixes_for_finding(&fixes, "mechanical:dfm:wall:plate")
            .next()
            .is_none()
    );
}

#[test]
fn layer_labels_prettify_ids_and_name_the_internal_gasket_top() {
    assert_eq!(mechanical_layer_label("top-case", true), "Top case");
    assert_eq!(mechanical_layer_label("top-case", false), "Top case");
    assert_eq!(mechanical_layer_label("pcb", false), "PCB");
    assert_eq!(mechanical_layer_label("plate-foam", false), "Plate foam");
}

#[test]
fn review_regressions_walled_tray_integrated_frame_live_values_and_disabled_foams() {
    use boardstudio_core_mechanical::mechanical::change::MechanicalDimension as D;
    use boardstudio_model::model::MechanicalStackLayer;

    // H1: live_dimension_value reads newer configuration values even when a previous
    // descriptor still carries the older resolved value.
    let mut cfg = configuration();
    cfg.wall_thickness = 3.5;
    cfg.bottom_thickness = 4.2;
    assert_eq!(live_dimension_value(&cfg, D::WallThickness, 2.0), 3.5);
    assert_eq!(live_dimension_value(&cfg, D::BottomThickness, 2.0), 4.2);

    // H2 & M1: a walled tray's BottomCase has z_max > 0 (wall reaches plate_to_pcb),
    // yet must sort below PCB by slab elevation; gasket pads and spacers are omitted.
    let descriptors = vec![
        descriptor("plate", "Plate", BodyRole::Plate, 3.5, 5.0, 1.5),
        descriptor("plate-foam", "Plate foam", BodyRole::Foam, 0.0, 3.0, 3.0),
        descriptor(
            "bottom",
            "Bottom case",
            BodyRole::BottomCase,
            -5.6,
            3.5,
            2.0,
        ),
        descriptor(
            "gasket-pad-1",
            "Gasket",
            BodyRole::GasketElement,
            2.0,
            3.5,
            1.5,
        ),
        descriptor("spacer:m1", "Spacer", BodyRole::Spacer, -3.6, 0.0, 3.6),
    ];
    let stack = vec![
        MechanicalStackLayer {
            id: "plate".into(),
            z: 3.5,
            thickness: 1.5,
        },
        MechanicalStackLayer {
            id: "plate-foam".into(),
            z: 0.0,
            thickness: 3.0,
        },
        MechanicalStackLayer {
            id: "pcb".into(),
            z: -1.6,
            thickness: 1.6,
        },
        MechanicalStackLayer {
            id: "battery".into(),
            z: -3.6,
            thickness: 2.0,
        },
        MechanicalStackLayer {
            id: "bottom".into(),
            z: -5.6,
            thickness: 2.0,
        },
    ];
    let preview = stackup_preview_rows_with_stack(&descriptors, &stack, 1.6);
    let ids: Vec<&str> = preview.iter().map(|row| row.id.as_str()).collect();
    assert_eq!(ids, ["plate", "plate-foam", "pcb", "battery", "bottom"]);

    // H3: integrated plate frame Lid has descriptor.z_min at case floor (-3.6) while
    // stack slab stays at plate_to_pcb (3.5) — plate must remain above PCB.
    let integrated_descriptors = vec![
        descriptor("plate", "Plate", BodyRole::Plate, -3.6, 5.0, 1.5),
        descriptor(
            "bottom",
            "Bottom case",
            BodyRole::BottomCase,
            -5.6,
            -3.6,
            2.0,
        ),
    ];
    let integrated_stack = vec![
        MechanicalStackLayer {
            id: "plate".into(),
            z: 3.5,
            thickness: 1.5,
        },
        MechanicalStackLayer {
            id: "pcb".into(),
            z: -1.6,
            thickness: 1.6,
        },
        MechanicalStackLayer {
            id: "bottom".into(),
            z: -5.6,
            thickness: 2.0,
        },
    ];
    let integrated_assembly = assembly_with(
        serde_json::to_value(&integrated_stack).unwrap(),
        integrated_descriptors.clone(),
    );
    let layers = visible_mechanical_layers(&integrated_assembly);
    let layer_ids: Vec<&str> = layers.iter().map(|row| row.id.as_str()).collect();
    assert_eq!(layer_ids, ["plate", "pcb", "bottom"]);
    assert!((layers[0].z - 3.5).abs() < 1e-6);

    let integrated_preview =
        stackup_preview_rows_with_stack(&integrated_descriptors, &integrated_stack, 1.6);
    let preview_ids: Vec<&str> = integrated_preview
        .iter()
        .map(|row| row.id.as_str())
        .collect();
    assert_eq!(preview_ids, ["plate", "pcb", "bottom"]);

    // M2: disabled (0 mm) foams remain configurable process targets even when Core omits
    // zero-thickness foam bodies from part_descriptors.
    let mut no_foam_cfg = configuration();
    no_foam_cfg.plate_foam_thickness = 0.0;
    no_foam_cfg.bottom_foam_thickness = 0.0;
    let targets = process_targets(&no_foam_cfg, Some(&integrated_assembly));
    assert!(targets.iter().any(|t| t.part_id == "plate-foam"));
    assert!(targets.iter().any(|t| t.part_id == "bottom-foam"));
}
