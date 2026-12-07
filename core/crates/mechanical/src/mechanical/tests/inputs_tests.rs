use crate::mechanical::MechanicalTarget;
use crate::mechanical::inputs::*;
use crate::model::*;
use crate::test_support::*;

/// Test adapter: these configuration cases are independent of the accepted
/// contours, so they resolve without a contour projection.
fn resolve_inputs(
    document: &ProjectDoc,
    target: &MechanicalTarget,
) -> Result<MechanicalInputs, String> {
    effective_inputs(document, &[], target)
}

#[test]
fn canonical_configuration_resolves_to_itself() {
    let mut document = ProjectDoc::empty("doc", "Fixture");
    document.boards.push(board("board", vec![], 1.6));
    let mut canonical = configuration("board");
    canonical.clearance = 0.4;
    // The defaulting pass always materializes the stabilizer proposal list.
    canonical.stabilizers = Some(vec![]);
    document.mechanical = Some(canonical.clone());

    let inputs = resolve_inputs(
        &document,
        &MechanicalTarget::Board {
            board_id: "board".into(),
        },
    )
    .unwrap();

    assert_eq!(inputs.board_id, "board");
    assert_eq!(inputs.configuration, canonical);
}

#[test]
fn legacy_instance_overlays_the_shared_construction() {
    let mut common = configuration("shared");
    common.method = PlateMethod::Cnc;
    common.mount = MechanicalMount::Rigid;
    common.plate_thickness = 4.0;
    common.profiles = vec![profile("shared")];
    common.hardware = Some(vec![hardware_specification("shared")]);
    common.critical_fits = Some(vec![critical_fit("shared")]);
    common.gasket_layout = Some(gasket_layout(vec![anchor("shared-support")]));

    let mut local = configuration("board");
    local.method = PlateMethod::Printed;
    local.plate_thickness = 1.0;
    local.openings = Some(vec![opening("local-opening")]);
    local.mounts = vec![mount("local-mount", 1.0, 2.0)];
    local.closure_mounts = Some(vec![mount("local-closure", 1.0, 2.0)]);
    local.battery = Some(battery());
    local.stabilizers = Some(vec![stabilizer()]);
    local.gasket_layout = Some(gasket_layout(vec![anchor("local-support")]));

    let document = document_with(
        board("board", vec![], 1.6),
        hardware(
            vec![instance(
                "left",
                "board",
                MechanicalConstructionOwnership::Legacy,
                Some(local),
            )],
            Some(common.clone()),
            HardwareTransport::None,
        ),
    );

    let inputs = resolve_inputs(
        &document,
        &MechanicalTarget::Instance {
            instance_id: "left".into(),
        },
    )
    .unwrap();
    let configuration = inputs.configuration;

    // Overlaid shared fields.
    assert_eq!(configuration.method, PlateMethod::Cnc);
    assert_eq!(configuration.mount, MechanicalMount::Rigid);
    assert_eq!(configuration.plate_thickness, 4.0);
    assert_eq!(configuration.profiles, common.profiles);
    assert_eq!(configuration.hardware, common.hardware);
    assert_eq!(configuration.critical_fits, common.critical_fits);
    // The shared layout keeps the instance's own supports.
    let layout = configuration.gasket_layout.clone().unwrap();
    assert_eq!(layout.length, 99.0);
    assert_eq!(layout.supports, vec![anchor("local-support")]);
    // Local-only fields survive the overlay.
    assert_eq!(configuration.openings, Some(vec![opening("local-opening")]));
    assert_eq!(configuration.mounts, vec![mount("local-mount", 1.0, 2.0)]);
    assert_eq!(
        configuration.closure_mounts,
        Some(vec![mount("local-closure", 1.0, 2.0)])
    );
    assert_eq!(configuration.battery, Some(battery()));
    // The defaulting pass recomputes the stabilizer proposal list; this board
    // has no wide MX keycap part, so the list is empty.
    assert_eq!(configuration.stabilizers, Some(vec![]));
    assert_eq!(configuration.board_id, "board");
    assert_eq!(configuration.pcb_thickness, 1.6);
}

#[test]
fn legacy_instance_without_a_shared_source_falls_back_to_the_first_instance() {
    let mut primary = configuration("board");
    primary.method = PlateMethod::Cnc;
    primary.plate_thickness = 3.0;
    primary.openings = Some(vec![opening("primary-opening")]);
    primary.mounts = vec![mount("primary-mount", 1.0, 2.0)];

    let document = document_with(
        board("board", vec![], 1.6),
        hardware(
            vec![
                instance(
                    "primary",
                    "board",
                    MechanicalConstructionOwnership::Legacy,
                    Some(primary),
                ),
                instance(
                    "secondary",
                    "board",
                    MechanicalConstructionOwnership::Legacy,
                    None,
                ),
            ],
            None,
            HardwareTransport::None,
        ),
    );

    let inputs = resolve_inputs(
        &document,
        &MechanicalTarget::Instance {
            instance_id: "secondary".into(),
        },
    )
    .unwrap();
    let configuration = inputs.configuration;

    assert_eq!(configuration.method, PlateMethod::Cnc);
    assert_eq!(configuration.plate_thickness, 3.0);
    // The target had no local configuration, so its board-local features clear.
    assert!(configuration.openings.is_none());
    assert!(configuration.mounts.is_empty());
    assert!(configuration.closure_mounts.is_none());
    assert!(configuration.battery.is_none());
    assert_eq!(configuration.board_id, "board");
    assert_eq!(configuration.pcb_thickness, 1.6);
}

#[test]
fn local_instance_ignores_the_shared_overlay() {
    let mut common = configuration("shared");
    common.method = PlateMethod::Cnc;
    common.plate_thickness = 9.0;

    let mut local = configuration("board");
    local.method = PlateMethod::Printed;
    local.plate_thickness = 1.0;

    let document = document_with(
        board("board", vec![], 1.6),
        hardware(
            vec![instance(
                "left",
                "board",
                MechanicalConstructionOwnership::Local,
                Some(local),
            )],
            Some(common),
            HardwareTransport::None,
        ),
    );

    let inputs = resolve_inputs(
        &document,
        &MechanicalTarget::Instance {
            instance_id: "left".into(),
        },
    )
    .unwrap();

    assert_eq!(inputs.configuration.method, PlateMethod::Printed);
    assert_eq!(inputs.configuration.plate_thickness, 1.0);
}

#[test]
fn pair_instance_uses_the_pairs_shared_construction() {
    let mut local = configuration("board");
    local.method = PlateMethod::Printed;
    local.plate_thickness = 1.0;
    local.openings = Some(vec![opening("local-opening")]);

    let mut hardware_with_pair = hardware(
        vec![instance(
            "left",
            "board",
            MechanicalConstructionOwnership::Pair,
            Some(local),
        )],
        None,
        HardwareTransport::None,
    );
    hardware_with_pair.pairs.push(mirror_pair(
        "pair-left-right",
        ["left", "right"],
        pose(0.0, 0.0, 0.0),
        pair_construction(),
        vec![],
    ));
    let document = document_with(board("board", vec![], 1.6), hardware_with_pair);

    let inputs = resolve_inputs(
        &document,
        &MechanicalTarget::Instance {
            instance_id: "left".into(),
        },
    )
    .unwrap();

    assert_eq!(inputs.configuration.method, PlateMethod::Cnc);
    assert_eq!(inputs.configuration.plate_thickness, 7.0);
    assert_eq!(
        inputs.configuration.openings,
        Some(vec![opening("local-opening")])
    );
    assert_eq!(inputs.configuration.board_id, "board");
    assert_eq!(inputs.configuration.pcb_thickness, 1.6);

    // A `Pair` instance with no owning pair behaves local.
    let mut hardware_with_pair = hardware(
        vec![instance(
            "solo",
            "board",
            MechanicalConstructionOwnership::Pair,
            Some(configuration("board")),
        )],
        None,
        HardwareTransport::None,
    );
    hardware_with_pair.pairs.push(mirror_pair(
        "pair-a-b",
        ["a", "b"],
        pose(0.0, 0.0, 0.0),
        pair_construction(),
        vec![],
    ));
    let document = document_with(board("board", vec![], 1.6), hardware_with_pair);
    let inputs = resolve_inputs(
        &document,
        &MechanicalTarget::Instance {
            instance_id: "solo".into(),
        },
    )
    .unwrap();
    assert_eq!(inputs.configuration.method, PlateMethod::Printed);
}

#[test]
fn wireless_battery_defaults_never_replace_an_authored_battery() {
    let mut document = bare_switch_board(Some("ceoloide/switch_mx"), 1);
    document.hardware = Some(hardware(vec![], None, HardwareTransport::Wireless));
    document.mechanical = Some(configuration("board"));
    let target = MechanicalTarget::Board {
        board_id: "board".into(),
    };
    let inputs = resolve_inputs(&document, &target).unwrap();
    assert!(inputs.configuration.battery.is_none());

    document.mechanical.as_mut().unwrap().battery = Some(battery());
    let inputs = resolve_inputs(&document, &target).unwrap();
    assert_eq!(inputs.configuration.battery, Some(battery()));
    assert_eq!(inputs.configuration.battery_height, battery().size.z);
}

#[test]
fn ineligible_targets_return_an_error() {
    // No canonical configuration at all.
    let empty = ProjectDoc::empty("doc", "Fixture");
    assert!(
        resolve_inputs(
            &empty,
            &MechanicalTarget::Board {
                board_id: "board".into(),
            },
        )
        .is_err()
    );

    let mut document = ProjectDoc::empty("doc", "Fixture");
    document.boards.push(board("board", vec![], 1.6));
    let target = MechanicalTarget::Board {
        board_id: "board".into(),
    };
    document.mechanical_disabled = true;
    assert!(resolve_inputs(&document, &target).is_err());
    document.mechanical_disabled = false;

    // An outline admits Auto even without parts, and a configuration for
    // another board must not be borrowed.
    let accepted = [BoardContours {
        board_id: "board".into(),
        contours: vec![rectangle(0.0, 0.0, 20.0, 20.0)],
    }];
    for stored in [None, Some(configuration("other"))] {
        document.mechanical = stored;
        let inputs = effective_inputs(&document, &accepted, &target).unwrap();
        assert_eq!(inputs.configuration.board_id, "board");
        assert!(inputs.configuration.mounts.is_empty());
    }

    // No hardware configuration at all.
    assert!(
        resolve_inputs(
            &document,
            &MechanicalTarget::Instance {
                instance_id: "left".into(),
            },
        )
        .is_err()
    );

    // Hardware without the requested instance.
    document.hardware = Some(hardware(vec![], None, HardwareTransport::None));
    assert!(
        resolve_inputs(
            &document,
            &MechanicalTarget::Instance {
                instance_id: "left".into(),
            },
        )
        .is_err()
    );

    // Instance whose board is not in the document.
    document.hardware = Some(hardware(
        vec![instance(
            "left",
            "ghost",
            MechanicalConstructionOwnership::Legacy,
            Some(configuration("ghost")),
        )],
        None,
        HardwareTransport::None,
    ));
    assert!(
        resolve_inputs(
            &document,
            &MechanicalTarget::Instance {
                instance_id: "left".into(),
            },
        )
        .is_err()
    );
}

#[test]
fn a_flipped_instance_mirrors_parts_references_and_contours() {
    let mut document = ProjectDoc::empty("doc", "Fixture");
    document.outline.push(OutlineFeature::Rect {
        anchor_part_id: None,
        id: "outline".into(),
        center: Vec2 { x: 0.0, y: 0.0 },
        size: Vec2 { x: 80.0, y: 60.0 },
        radius: 0.0,
        rotation: None,
        operation: Operation::Add,
    });
    let mut board = board("board", vec![], 1.6);
    board.outline_ids = vec!["outline".into()];
    board.part_ids = vec!["left-switch".into(), "right-switch".into()];
    document.boards.push(board);
    document
        .parts
        .push(part_at("left-switch", "switch", 3.0, 2.0));
    document
        .parts
        .push(part_at("right-switch", "switch", 40.0, 2.0));
    document.board_references.push(
        serde_json::from_value(serde_json::json!({
            "id": "reference", "boardId": "board", "assetId": "asset",
            "enabled": true,
            "pose": { "at": { "x": 0.0, "y": 0.0 }, "rotation": 0.0 },
            "elevation": 0.0, "modelAssets": {}
        }))
        .unwrap(),
    );
    let mut flipped = instance(
        "left",
        "board",
        MechanicalConstructionOwnership::Local,
        Some(configuration("board")),
    );
    flipped.flipped = true;
    document.hardware = Some(hardware(vec![flipped], None, HardwareTransport::None));

    let (effective, contours) = effective_document(
        &document,
        &MechanicalTarget::Instance {
            instance_id: "left".into(),
        },
    )
    .unwrap();

    assert_eq!(effective.physical_instance_id.as_deref(), Some("left"));
    let mirrored = effective
        .parts
        .iter()
        .find(|part| part.id == "left-switch")
        .unwrap();
    assert_eq!(mirrored.pose.at.x, -3.0);
    assert_eq!(mirrored.side, Side::Back);
    assert_eq!(
        mirrored.generator_parameters.as_ref().unwrap()["side"],
        serde_json::Value::String("B".into())
    );
    assert_eq!(
        effective
            .parts
            .iter()
            .find(|part| part.id == "right-switch")
            .unwrap()
            .pose
            .at
            .x,
        -40.0
    );
    assert!(!effective.board_references[0].enabled);

    // The returned target contours negate X and reverse the point order.
    let (cache, _, _) = crate::geometry::outlines(&document, None, &[]);
    let (per_board, _, _) = crate::geometry::board_contours(&document, &cache);
    let mut expected = per_board
        .into_iter()
        .find(|entry| entry.board_id == "board")
        .unwrap()
        .contours;
    for contour in &mut expected {
        for point in &mut contour.points {
            point.x = -point.x;
        }
        contour.points.reverse();
    }
    assert_eq!(contours, expected);
    assert!(!contours.is_empty(), "the board outline resolves");
}

#[test]
fn stabilizer_defaults_propose_wide_keys_and_preserve_authored_geometry() {
    let definition = generator_definition("mx", "ceoloide/switch_mx", serde_json::json!({}));
    let mut document = ProjectDoc::empty("defaults", "Defaults");
    document.definitions.push(definition);
    for (id, units) in [
        ("2u", 2.),
        ("3u", 3.),
        ("6u", 6.),
        ("6.25u", 6.25),
        ("7u", 7.),
        ("custom", 7.),
    ] {
        let mut part = part_at(id, "mx", 0., 0.);
        part.keycap = Some(Vec2 {
            x: 19.05 * units - 1.,
            y: 18.05,
        });
        document.parts.push(part);
    }
    document.boards.push(board(
        "board",
        document.parts.iter().map(|part| part.id.clone()).collect(),
        1.6,
    ));
    let mut config = configuration("board");
    let explicit = MechanicalStabilizerOverride {
        part_id: "custom".into(),
        units: 3.0,
        rotation: Some(43.0),
        kind: MechanicalStabilizerKind::PlateMount,
        profile: Some(profile("custom")),
    };
    config.stabilizers = Some(vec![explicit.clone()]);
    let result = apply_mechanical_defaults(&document, config, "board", false);
    let stabilizers = result.stabilizers.unwrap();
    assert_eq!(stabilizers.len(), 6);
    assert!(stabilizers.contains(&explicit));
    for (part_id, expected_units) in [
        ("2u", 2.),
        ("3u", 3.),
        ("6u", 6.),
        ("6.25u", 6.25),
        ("7u", 7.),
    ] {
        assert!(
            stabilizers
                .iter()
                .any(|s| s.part_id == part_id && s.units == expected_units),
            "expected {part_id} -> {expected_units}u"
        );
    }
}

fn linked_fit_document(
    kind: MechanicalFeatureKind,
    id: &str,
    value: MechanicalFeatureValue,
) -> ProjectDoc {
    let members = ["left", "right"];
    let mut hardware = hardware(
        members
            .map(|member| {
                instance(
                    member,
                    "board",
                    MechanicalConstructionOwnership::Local,
                    Some(configuration("board")),
                )
            })
            .into(),
        None,
        HardwareTransport::None,
    );
    hardware.pairs.push(mirror_pair(
        "pair-left-right",
        members,
        pose(0.0, 0.0, 0.0),
        pair_construction(),
        vec![MechanicalFeature {
            id: id.into(),
            kind,
            author: "left".into(),
            value,
            members: members
                .map(|member| MechanicalFeatureMember {
                    instance_id: member.into(),
                    feature_id: id.into(),
                    state: MechanicalFeatureState::Linked,
                })
                .into(),
        }],
    ));
    document_with(board("board", vec![], 1.6), hardware)
}

fn right_fit_inputs(document: &ProjectDoc) -> MechanicalInputs {
    effective_inputs(
        document,
        &[BoardContours {
            board_id: "board".into(),
            contours: vec![rectangle(-10.0, -10.0, 10.0, 10.0)],
        }],
        &MechanicalTarget::Instance {
            instance_id: "right".into(),
        },
    )
    .unwrap()
}

#[test]
fn a_linked_wall_opening_can_cross_the_board_edge_and_overlap_a_local_opening() {
    let mut port = opening("port");
    for vertex in &mut port.vertices {
        vertex.point.x += 9.0;
    }
    let mut document = linked_fit_document(
        MechanicalFeatureKind::Opening,
        "port",
        MechanicalFeatureValue::Opening { opening: port },
    );
    for overlaps_local in [false, true] {
        if overlaps_local {
            let mut local = opening("local-port");
            for vertex in &mut local.vertices {
                vertex.point.x = -9.0 - vertex.point.x;
            }
            document.hardware.as_mut().unwrap().instances[1]
                .mechanical
                .as_mut()
                .unwrap()
                .openings = Some(vec![local]);
        }
        let inputs = right_fit_inputs(&document);
        let openings = inputs.configuration.openings.as_ref().unwrap();
        let port = openings
            .iter()
            .find(|opening| opening.id == "port")
            .unwrap();
        assert_eq!(openings.len(), 1 + usize::from(overlaps_local));
        assert!(port.vertices.iter().any(|vertex| vertex.point.x < -10.0));
        assert!(port.vertices.iter().any(|vertex| vertex.point.x > -10.0));
        assert!(inputs.case_findings_are_clear(), "{:?}", inputs.findings);
        assert!(inputs.findings.is_empty(), "{:?}", inputs.findings);
    }
}

#[test]
fn linked_mount_fit_uses_the_envelope_for_case_and_the_drill_for_pcb() {
    use MechanicalFeatureKind::{ClosureMount, Mount};
    for (kind, hole_diameter, expected) in [
        (ClosureMount, 2.0, None),
        (Mount, 2.0, Some(Scope::Case)),
        (ClosureMount, 5.0, Some(Scope::Pcb)),
    ] {
        // The center is 2 mm from the edge. The 6 mm boss always crosses it.
        let mut linked = mount("edge-mount", 8.0, 0.0);
        linked.kind = crate::model::MountKind::Boss;
        linked.boss_diameter = Some(6.0);
        linked.hole_diameter = hole_diameter;
        let document = linked_fit_document(
            kind,
            "edge-mount",
            MechanicalFeatureValue::Mount { mount: linked },
        );
        let inputs = right_fit_inputs(&document);
        let reflected = match kind {
            ClosureMount => inputs.configuration.closure_mounts.as_deref().unwrap(),
            _ => &inputs.configuration.mounts,
        };
        assert!((reflected[0].at.x + 8.0).abs() < 1e-9);
        assert_eq!(inputs.findings.len(), usize::from(expected.is_some()));
        if let Some(scope) = expected {
            let finding = &inputs.findings[0];
            assert_eq!(finding.scope, scope);
            assert_eq!(finding.target_ids, ["board", "right", "edge-mount"]);
        }
    }
}

fn bare_switch_board(source: Option<&str>, keys_per_side: usize) -> ProjectDoc {
    let mut document = ProjectDoc::empty("auto", "Bare switch board");
    document.definitions.push(match source {
        Some(source) => generator_definition("switch", source, serde_json::json!({})),
        None => definition("switch", "switch", None),
    });
    for row in 0..keys_per_side {
        for column in 0..keys_per_side {
            document.parts.push(part_at(
                &format!("key-{row}-{column}"),
                "switch",
                20.0 + column as f64 * 19.05,
                10.0 + row as f64 * 19.05,
            ));
        }
    }
    document.boards.push(board(
        "board",
        document.parts.iter().map(|part| part.id.clone()).collect(),
        1.6,
    ));
    document
}

#[test]
fn bare_switch_boards_resolve_to_buildable_cases_without_writing_to_the_document() {
    for (source, keys, thickness, datum, diagnostic) in [
        (Some("ceoloide/switch_mx"), 3, 1.5, 5.0, None),
        (
            Some("ceoloide/switch_choc_v1_v2"),
            1,
            1.3,
            3.5,
            Some(("choc-v1-default", Severity::Info)),
        ),
        (Some("ceoloide/switch_gateron_ks27_ks33"), 1, 1.2, 4.0, None),
        (
            None,
            1,
            1.5,
            5.0,
            Some(("provisional-switch-cutout", Severity::Warning)),
        ),
    ] {
        let document = bare_switch_board(source, keys);
        let before = document.clone();
        let target = MechanicalTarget::Board {
            board_id: "board".into(),
        };
        let inputs = effective_inputs(&document, &[], &target).unwrap();
        let (projected, contours) = effective_document(&document, &target).unwrap();
        let config = projected.mechanical.as_ref().unwrap();
        assert_eq!(config, &inputs.configuration);
        assert_eq!(contours, inputs.board_contours);
        assert_eq!(document, before);
        assert!(projected.outline.is_empty());
        assert_eq!(config.method, PlateMethod::Printed);
        assert_eq!(config.mount, MechanicalMount::Tray);
        assert_eq!(config.wall_thickness, 2.0);
        assert_eq!(config.bottom_thickness, 3.0);
        assert_eq!(config.clearance, 0.4);
        assert_eq!(
            config.plate_foam_thickness,
            crate::mechanical::default_plate_foam_thickness(config.plate_to_pcb)
        );
        assert_eq!(
            config.bottom_foam_thickness,
            crate::mechanical::DEFAULT_BOTTOM_FOAM_THICKNESS
        );
        assert!(config.closure_mounts.is_none());
        let assembly = super::super::resolve(&projected, &contours);
        assert!(
            !assembly.generation_blocked,
            "{source:?} {:#?}",
            assembly.diagnostics
        );
        let warning = fallback_contour_finding("board");
        assert!(assembly.diagnostics.contains(&warning));
        if let Some((code, severity)) = diagnostic {
            assert!(
                assembly.diagnostics.iter().any(|finding| {
                    finding.id == format!("mechanical:{code}:key-0-0")
                        && finding.severity == severity
                }),
                "{source:?}: {:#?}",
                assembly.diagnostics
            );
        }
        let cutouts: Vec<_> = assembly
            .plate_contours
            .iter()
            .filter(|contour| contour.hole)
            .filter(|contour| {
                let (min, max) = crate::geometry2d::points_bounds(&contour.points);
                (max.x - min.x - 14.0).abs() < 1e-3 && (max.y - min.y - 14.0).abs() < 1e-3
            })
            .collect();
        assert_eq!(cutouts.len(), keys * keys);
        for cutout in cutouts {
            let (min, max) = crate::geometry2d::points_bounds(&cutout.points);
            assert!((max.x - min.x - 14.0).abs() < 1e-6);
            assert!((max.y - min.y - 14.0).abs() < 1e-6);
        }
        let plate = assembly
            .stack
            .iter()
            .find(|layer| layer.id == "plate")
            .unwrap();
        assert_eq!(plate.thickness, thickness);
        assert_eq!(plate.z + plate.thickness, datum);
        let bottom = assembly
            .case
            .bodies
            .iter()
            .find(|item| item.body.id == "bottom")
            .unwrap();
        assert!(
            -config.pcb_thickness - (bottom.body.z.unwrap() + bottom.body.thickness) >= 2.5 - 1e-9
        );
        let process = config
            .part_processes
            .as_ref()
            .unwrap()
            .iter()
            .find(|process| process.part_id == "bottom")
            .unwrap();
        assert_eq!(
            process.profile,
            Some(ManufacturingProcessProfile::Jlc3dpFdm)
        );
        assert_eq!(process.material, "PLA");
        // Monolithic recessed tray uses PCB floor standoffs and emits zero shell closure mounts.
        assert!(assembly.suggested_mounts.is_empty());
        if keys > 1 {
            assert!(!assembly.suggested_suspension_mounts.is_empty());
            let prepared = prepare_body(bottom);
            let details = BodyDetails::new(&prepared);
            let placed = details.regions.iter().flat_map(|region| &region.mounts);
            assert!(assembly.suggested_suspension_mounts.iter().all(|mount| {
                placed
                    .clone()
                    .any(|candidate| candidate.id == mount.id && candidate.boss.is_some())
            }));
        }
    }
}

#[test]
fn compact_wireless_auto_board_omits_the_battery_with_a_warning() {
    let mut document = bare_switch_board(Some("ceoloide/switch_mx"), 1);
    document.hardware = Some(hardware(vec![], None, HardwareTransport::Wireless));
    let target = MechanicalTarget::Board {
        board_id: "board".into(),
    };
    let inputs = effective_inputs(&document, &[], &target).unwrap();
    assert!(inputs.configuration.battery.is_none());
    assert_eq!(inputs.configuration.battery_height, 0.0);
    let (projected, contours) = effective_document(&document, &target).unwrap();
    let assembly = super::super::resolve(&projected, &contours);
    assert!(!assembly.generation_blocked, "{:#?}", assembly.diagnostics);
    let warning = battery_omitted_finding("board");
    assert!(inputs.findings.contains(&warning));
    assert!(assembly.diagnostics.contains(&warning));
    assert!(assembly.stack.iter().all(|layer| layer.id != "battery"));
}

#[test]
fn auto_resolution_keeps_incompatible_datums_and_invalid_dimensions_blocking() {
    let mut document = bare_switch_board(Some("ceoloide/switch_choc_v1_v2"), 2);
    document.parts[1].generator_parameters = Some(
        serde_json::from_value(
            serde_json::json!({"choc_v1_support": false, "choc_v2_support": true}),
        )
        .unwrap(),
    );
    let target = MechanicalTarget::Board {
        board_id: "board".into(),
    };
    let (mut projected, contours) = effective_document(&document, &target).unwrap();
    let assembly = super::super::resolve(&projected, &contours);
    assert!(assembly.generation_blocked);
    assert!(assembly.diagnostics.iter().any(|finding| {
        finding.id == "mechanical:switch-family"
            && finding.severity == Severity::Error
            && finding.target_ids == ["key-0-1"]
    }));

    document.parts[1].generator_parameters = None;
    (projected, _) = effective_document(&document, &target).unwrap();
    for invalid in [0.0, f64::NAN] {
        projected.mechanical.as_mut().unwrap().plate_to_pcb = invalid;
        let assembly = super::super::resolve(&projected, &contours);
        assert!(assembly.generation_blocked);
        assert!(assembly.diagnostics.iter().any(|finding| {
            finding.id == "mechanical:dimensions" && finding.severity == Severity::Error
        }));
    }
}

#[test]
fn the_first_auto_edit_is_atomic_and_disable_persists_for_board_and_instance() {
    use crate::mechanical::{MechanicalChange, MechanicalEdit, edit};
    use boardstudio_model::mechanical::change::MechanicalDimension;

    for instance_target in [false, true] {
        let mut document = bare_switch_board(Some("ceoloide/switch_mx"), 1);
        let target = if instance_target {
            let mut half = instance(
                "flipped",
                "board",
                MechanicalConstructionOwnership::Legacy,
                None,
            );
            half.flipped = true;
            document.hardware = Some(hardware(vec![half], None, HardwareTransport::None));
            let target = MechanicalTarget::Instance {
                instance_id: "flipped".into(),
            };
            document.mechanical_disabled = true;
            assert!(effective_inputs(&document, &[], &target).is_err());
            document.mechanical_disabled = false;
            target
        } else {
            MechanicalTarget::Board {
                board_id: "board".into(),
            }
        };
        let before = document.clone();
        let (projected, contours) = effective_document(&document, &target).unwrap();
        assert!(projected.mechanical.is_some());
        let (min, max) = crate::geometry2d::points_bounds(&contours[0].points);
        assert!(if instance_target {
            max.x < 0.0
        } else {
            min.x > 0.0
        });
        let assembly = super::super::resolve(&projected, &contours);
        assert!(!assembly.generation_blocked, "{:#?}", assembly.diagnostics);
        assert!(
            assembly
                .diagnostics
                .contains(&fallback_contour_finding("board"))
        );

        let edit = |change, document: &mut ProjectDoc| {
            edit::apply(
                document,
                &[],
                &MechanicalEdit {
                    target: target.clone(),
                    change,
                    mounting_hole: None,
                },
            )
        };
        let wall = |value| MechanicalChange::SetDimension {
            field: MechanicalDimension::WallThickness,
            value,
        };
        assert!(edit(wall(0.0), &mut document).is_err());
        assert_eq!(document, before);
        assert!(!edit(wall(3.0), &mut document).unwrap().is_empty());
        let stored = |document: &ProjectDoc| {
            if instance_target {
                let half = &document.hardware.as_ref().unwrap().instances[0];
                (
                    half.mechanical.as_ref().map(|config| config.wall_thickness),
                    half.mechanical_disabled,
                )
            } else {
                (
                    document
                        .mechanical
                        .as_ref()
                        .map(|config| config.wall_thickness),
                    document.mechanical_disabled,
                )
            }
        };
        assert_eq!(stored(&document), (Some(3.0), false));
        edit(MechanicalChange::Disable, &mut document).unwrap();
        assert_eq!(stored(&document), (None, true));
        assert!(
            effective_document(&document, &target)
                .unwrap()
                .0
                .mechanical
                .is_none()
        );
        assert!(
            edit(MechanicalChange::Disable, &mut document)
                .unwrap()
                .is_empty()
        );
    }
}

#[test]
fn wide_keys_with_no_qualified_stabilizer_keep_the_switch_cutout() {
    for (source, width, code) in [
        ("ceoloide/switch_mx", 56.0, "stabilizer-size"),
        ("ceoloide/switch_mx", 113.3, "stabilizer-size"),
        ("ceoloide/switch_mx", 132.35, "stabilizer-size"),
        ("ceoloide/switch_choc_v1_v2", 34.0, "stabilizer-proposal"),
    ] {
        let mut document = bare_switch_board(Some(source), 1);
        document.parts[0].keycap = Some(Vec2 { x: width, y: 17.0 });
        let target = MechanicalTarget::Board {
            board_id: "board".into(),
        };
        let (projected, contours) = effective_document(&document, &target).unwrap();
        let assembly = super::super::resolve(&projected, &contours);
        assert!(
            !assembly.generation_blocked,
            "{source} {width}: {:#?}",
            assembly.diagnostics
        );
        // The switch cutout survives; smaller Ø4.4 driver-access holes for tray
        // standoffs may accompany it.
        let switch_cutouts = assembly
            .plate_contours
            .iter()
            .filter(|contour| {
                if !contour.hole {
                    return false;
                }
                let (min, max) = crate::geometry2d::points_bounds(&contour.points);
                max.x - min.x > 10.0 && max.y - min.y > 10.0
            })
            .count();
        assert_eq!(switch_cutouts, 1);
        assert!(
            assembly.diagnostics.iter().any(|finding| {
                finding.id == format!("mechanical:{code}:key-0-0")
                    && finding.severity == Severity::Warning
            }),
            "{source} {width}: {:#?}",
            assembly.diagnostics
        );
    }
}

#[test]
fn auto_mechanical_remains_active_even_when_legacy_case_bodies_present() {
    use crate::mechanical::{MechanicalChange, MechanicalEdit, edit};
    let mut fixture =
        serde_json::to_value(bare_switch_board(Some("ceoloide/switch_mx"), 2)).unwrap();
    fixture["formatVersion"] = serde_json::json!(9);
    fixture["caseBodies"] = serde_json::json!([{
        "id": "legacy-plate", "name": "Authored plate", "boardId": "board",
        "kind": "plate", "thickness": 1.5, "clearance": 0.0
    }]);
    let mut doc: ProjectDoc = serde_json::from_value(fixture).unwrap();
    let target = MechanicalTarget::Board {
        board_id: "board".into(),
    };
    let (effective, _) = effective_document(&doc, &target).unwrap();
    assert!(effective.mechanical.is_some());
    assert!(effective_inputs(&doc, &[], &target).is_ok());
    edit::apply(
        &mut doc,
        &[],
        &MechanicalEdit {
            target: target.clone(),
            change: MechanicalChange::Enable,
            mounting_hole: Some(Box::new(mounting_hole_template())),
        },
    )
    .unwrap();
    assert!(
        effective_document(&doc, &target)
            .unwrap()
            .0
            .mechanical
            .is_some()
    );
}

#[test]
fn unrelated_edits_leave_wireless_battery_placement_derived() {
    use crate::mechanical::{MechanicalChange, MechanicalEdit, edit};
    use boardstudio_model::mechanical::change::MechanicalDimension;
    let mut doc = bare_switch_board(Some("ceoloide/switch_mx"), 4);
    // Keep an unobstructed center underside zone across all soldered switches.
    doc.parts.retain(|part| {
        !matches!(
            part.id.as_str(),
            "key-1-1" | "key-1-2" | "key-2-1" | "key-2-2"
        )
    });
    let remaining: Vec<String> = doc.parts.iter().map(|part| part.id.clone()).collect();
    doc.boards[0].part_ids = remaining;
    for part in &mut doc.parts {
        part.generator_parameters = Some(std::collections::BTreeMap::from([(
            "hotswap".into(),
            serde_json::json!(false),
        )]));
    }
    doc.hardware = Some(hardware(vec![], None, HardwareTransport::Wireless));
    let target = MechanicalTarget::Board {
        board_id: "board".into(),
    };
    let first = effective_inputs(&doc, &[], &target)
        .unwrap()
        .configuration
        .battery
        .unwrap();
    edit::apply(
        &mut doc,
        &[],
        &MechanicalEdit {
            target: target.clone(),
            change: MechanicalChange::SetDimension {
                field: MechanicalDimension::WallThickness,
                value: 2.5,
            },
            mounting_hole: None,
        },
    )
    .unwrap();
    let stored = doc.mechanical.as_ref().unwrap();
    assert!(stored.battery.is_none());
    assert_eq!(stored.battery_height, 0.0);
    for part in &mut doc.parts {
        part.pose.at.x += 20.;
    }
    let moved = effective_inputs(&doc, &[], &target)
        .unwrap()
        .configuration
        .battery
        .unwrap();
    assert!((moved.at.x - first.at.x - 20.).abs() < 0.001);
}

#[test]
fn six_linked_gaskets_share_one_author_resolve_without_changing_placement_or_fit() {
    use crate::mechanical::{default_gasket_layout, default_internal_gasket, features};

    let mut local = configuration("board");
    local.mount = MechanicalMount::Gasket;
    local.bottom_thickness = 3.0;
    local.gasket_travel = Some(0.2);
    local.gasket_layout = Some(default_gasket_layout());
    local.internal_gasket = Some(InternalGasketConfiguration {
        support_count: 6,
        auto_count: Some(false),
        ..default_internal_gasket()
    });
    let construction = SharedEnclosureSpec::from_configuration(&local);
    let mut right = instance(
        "right",
        "board",
        MechanicalConstructionOwnership::Pair,
        Some(local.clone()),
    );
    right.half = "right".into();
    right.flipped = true;
    let mut hardware = hardware(
        vec![
            instance(
                "left",
                "board",
                MechanicalConstructionOwnership::Pair,
                Some(local),
            ),
            right,
        ],
        None,
        HardwareTransport::None,
    );
    hardware.topology = HardwareTopology::Split;
    // The translated reflection sends some supports outside the destination half.
    let mapping = pose(35.0, 0.0, 0.0);
    hardware.pairs.push(mirror_pair(
        "gasket-pair",
        ["left", "right"],
        mapping,
        construction,
        vec![],
    ));
    let mut document = document_with(board("board", vec![], 1.6), hardware);
    let contours = [BoardContours {
        board_id: "board".into(),
        contours: vec![rectangle(0.0, 0.0, 120.0, 84.0)],
    }];
    let generated = author_resolved_gasket_assembly(&document, &contours, "left").unwrap();
    assert_eq!(generated.len(), 6);
    let pair = &mut document.hardware.as_mut().unwrap().pairs[0];
    pair.features = generated
        .iter()
        .map(|support| MechanicalFeature {
            id: format!("shared/{}", support.id),
            kind: MechanicalFeatureKind::GasketSupport,
            author: "left".into(),
            value: MechanicalFeatureValue::GasketSupport {
                anchor: MechanicalGasketAnchor {
                    region_id: support.region_id.clone(),
                    outline_key: support.outline_key.clone(),
                    width: Some(support.width),
                    length: Some(support.length),
                    ..anchor_at(&support.id, support.anchor)
                },
            },
            members: vec![
                MechanicalFeatureMember {
                    instance_id: "left".into(),
                    feature_id: support.id.clone(),
                    state: MechanicalFeatureState::Linked,
                },
                MechanicalFeatureMember {
                    instance_id: "right".into(),
                    feature_id: format!("right/{}", support.id),
                    state: MechanicalFeatureState::Linked,
                },
            ],
        })
        .collect();

    let count_before = author_gasket_resolves();
    let actual = effective_inputs(
        &document,
        &contours,
        &MechanicalTarget::Instance {
            instance_id: "right".into(),
        },
    )
    .unwrap()
    .gasket_supports;
    assert_eq!(author_gasket_resolves() - count_before, 1);
    assert_eq!(actual.len(), 6);

    let hardware = document.hardware.as_ref().unwrap();
    let destination = crate::mechanical::expanded_outline(
        &destination_contours(&contours, &hardware.instances[1]),
        hardware.pairs[0].construction.clearance + hardware.pairs[0].construction.wall_thickness,
        document.revision,
    )
    .unwrap();
    // Unbatched reference resolves the full author assembly afresh for each member.
    for (actual, feature) in actual.iter().zip(&hardware.pairs[0].features) {
        let author = author_resolved_gasket_assembly(&document, &contours, "left")
            .unwrap()
            .into_iter()
            .find(|support| support.id == feature.members[0].feature_id)
            .unwrap();
        let mut expected = features::mirror_support(mapping, &author);
        expected.id.clone_from(&feature.members[1].feature_id);
        expected.pair_id = Some(feature.id.clone());
        expected.mirror_axis = None;
        if !super::super::inside_outline(expected.at, &destination) {
            expected.fit_error = Some(
                "The reflected gasket support does not associate with this half's board outline."
                    .into(),
            );
        }
        assert_eq!(actual, &expected);
    }
    assert!(actual.iter().any(|support| support.fit_error.is_none()));
    assert!(actual.iter().any(|support| support.fit_error.is_some()));
}

#[test]
fn linked_magnetic_rails_reflect_the_authors_resolved_frame() {
    use crate::mechanical::features::{inverse_pose, mirror_rail};
    use crate::mechanical::inputs::author_resolved_magnetic_rails;

    let assert_close = |a: f64, b: f64| assert!((a - b).abs() < 1e-6, "{a} != {b}");
    for (source, target, inverse) in [("left", "right", false), ("right", "left", true)] {
        let mut local = configuration("board");
        local.mount = MechanicalMount::Gasket;
        local.bottom_thickness = 3.0;
        local.gasket_travel = Some(0.2);
        local.gasket_layout = Some(crate::mechanical::default_gasket_layout());
        local.internal_gasket = Some(crate::mechanical::default_internal_gasket());
        local.architecture = Some(EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Plate,
            plate_mode: PlateMode::Plated,
            compression: None,
            closure: Some(CaseClosureSpec::default_magnetic_rails()),
            two_piece: None,
        });
        let construction = SharedEnclosureSpec::from_configuration(&local);
        let mut right = instance(
            "right",
            "board",
            MechanicalConstructionOwnership::Pair,
            Some(local.clone()),
        );
        right.half = "right".into();
        right.flipped = true;
        let mut hardware = hardware(
            vec![
                instance(
                    "left",
                    "board",
                    MechanicalConstructionOwnership::Pair,
                    Some(local),
                ),
                right,
            ],
            None,
            HardwareTransport::None,
        );
        hardware.topology = HardwareTopology::Split;
        let mapping = pose(35.0, 0.0, 0.0);
        hardware.pairs.push(mirror_pair(
            "rail-pair",
            ["left", "right"],
            mapping,
            construction,
            vec![],
        ));
        let mut document = document_with(board("board", vec![], 1.6), hardware);
        let contours = vec![BoardContours {
            board_id: "board".into(),
            contours: vec![rectangle(0.0, 0.0, 120.0, 84.0)],
        }];
        let generated = author_resolved_magnetic_rails(&document, &contours, source).unwrap();
        let author_rail = generated
            .iter()
            .find(|rail| rail.length >= 15.0)
            .cloned()
            .expect("expected at least one magnetic rail on author");
        let pair = &mut document.hardware.as_mut().unwrap().pairs[0];
        pair.features = vec![MechanicalFeature {
            id: format!("shared/{}", author_rail.id),
            kind: MechanicalFeatureKind::MagneticRail,
            author: source.into(),
            value: MechanicalFeatureValue::MagneticRail {
                rail: MagneticRailAnchor {
                    id: author_rail.id.clone(),
                    region_id: author_rail.region_id.clone(),
                    outline_key: author_rail.outline_key.clone(),
                    anchor: author_rail.anchor,
                    length: Some(author_rail.length),
                    placement: Some(GasketPlacement::User),
                    unlinked: false,
                    suppressed: false,
                },
            },
            members: vec![
                MechanicalFeatureMember {
                    instance_id: source.into(),
                    feature_id: author_rail.id.clone(),
                    state: MechanicalFeatureState::Linked,
                },
                MechanicalFeatureMember {
                    instance_id: target.into(),
                    feature_id: format!("{target}/{}", author_rail.id),
                    state: MechanicalFeatureState::Linked,
                },
            ],
        }];

        let author_inputs = effective_inputs(
            &document,
            &contours,
            &MechanicalTarget::Instance {
                instance_id: source.into(),
            },
        )
        .unwrap();
        let target_inputs = effective_inputs(
            &document,
            &contours,
            &MechanicalTarget::Instance {
                instance_id: target.into(),
            },
        )
        .unwrap();
        assert_eq!(author_inputs.magnetic_rails.len(), 1, "{source}");
        assert_eq!(target_inputs.magnetic_rails.len(), 1, "{target}");
        let authored = &author_inputs.magnetic_rails[0];
        let reflected = &target_inputs.magnetic_rails[0];
        assert_close(authored.at.x, author_rail.at.x);
        assert_close(authored.at.y, author_rail.at.y);

        let expected = mirror_rail(
            if inverse {
                inverse_pose(mapping)
            } else {
                mapping
            },
            &author_rail,
        );
        assert_close(reflected.at.x, expected.at.x);
        assert_close(reflected.at.y, expected.at.y);
        assert_close(reflected.channel_center.x, expected.channel_center.x);
        assert_close(reflected.channel_center.y, expected.channel_center.y);
        assert_close(reflected.tangent.x, expected.tangent.x);
        assert_close(reflected.tangent.y, expected.tangent.y);
        assert_close(reflected.normal.x, expected.normal.x);
        assert_close(reflected.normal.y, expected.normal.y);
        assert!(
            (reflected.at.x - author_rail.at.x).abs() > 1.0
                || (reflected.at.y - author_rail.at.y).abs() > 1.0
        );
        let board_inputs = effective_inputs(
            &document,
            &contours,
            &MechanicalTarget::Board {
                board_id: "board".into(),
            },
        )
        .unwrap();
        assert!(board_inputs.magnetic_rails.is_empty());

        // With an aligned split-pair pose, resolving the partner half places the linked
        // rail at its reflected geometry with zero "Outline changed" error.
        let mut aligned = document.clone();
        aligned.hardware.as_mut().unwrap().pairs[0].mapping = pose(0.0, 0.0, 0.0);
        let mut partner_doc = aligned.clone();
        partner_doc.physical_instance_id = Some(target.into());
        let partner_inputs = effective_inputs(
            &aligned,
            &contours,
            &MechanicalTarget::Instance {
                instance_id: target.into(),
            },
        )
        .unwrap();
        partner_doc.mechanical = Some(partner_inputs.configuration);
        let partner_assembly =
            crate::mechanical::resolve(&partner_doc, &partner_inputs.board_contours);
        let resolved_linked = partner_assembly
            .magnetic_rails
            .iter()
            .find(|rail| rail.id == format!("{target}/{}", author_rail.id))
            .expect("expected linked magnetic rail in partner assembly");
        assert_eq!(resolved_linked.fit_error, None);
        let aligned_expected = mirror_rail(pose(0.0, 0.0, 0.0), &author_rail);
        assert_close(resolved_linked.at.x, aligned_expected.at.x);
        assert_close(resolved_linked.at.y, aligned_expected.at.y);
    }
}
