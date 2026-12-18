use crate::case::readers::MountDetail;
use crate::geometry2d::{inside_outline, overlaps, points_bounds};
use crate::mechanical::battery_fit::BatteryObstacleQuery;
use crate::mechanical::keepouts::{KeepoutKind, KeepoutMap, edge_distance};
use crate::model::*;
use crate::test_support::{
    BodyDetails, body, body_openings, catalogue_definition, configuration, definition,
    generator_definition, hardware, part_at, prepare_body, rectangle, switch_document,
};
use serde_json::json;

fn configured(parts: Vec<Part>, definitions: Vec<PartDefinition>) -> ProjectDoc {
    let mut doc = switch_document(parts, definitions);
    let mut config = configuration("board");
    config.plate_foam_thickness = 0.;
    config.bottom_foam_thickness = 0.;
    config.clearance = 0.4;
    config.part_processes = Some(vec![MechanicalPartProcess {
        profile: Some(ManufacturingProcessProfile::Jlc3dpFdm),
        ..crate::mechanical::default_layer_process("bottom", PlateMethod::Printed, 2.)
    }]);
    doc.mechanical = Some(config);
    doc
}

fn mx() -> PartDefinition {
    let mut def = generator_definition("mx", "ceoloide/switch_mx", json!({"hotswap": true}));
    def.keycap = Some(Vec2 { x: 18., y: 18. });
    def
}

fn nano() -> PartDefinition {
    let mut def = definition(
        "nano",
        "controller",
        Some(("ceoloide/mcu_nice_nano", json!({}))),
    );
    def.courtyard = rectangle(-9.2, -16.82, 9.2, 18.284).points;
    def
}

// The oblique wall and the outer gasket lobe extend beyond the default
// cable's 12 mm recess limit. Exercise the full 18 mm reach with a boot
// qualified for that depth, without changing the connector location.
fn deep_recess_nano(part: &Part) -> PartDefinition {
    let mut definition = nano();
    definition.port_interfaces =
        crate::mechanical::ports::registry_port_interfaces(part, &definition);
    definition.port_interfaces[0].cable_access = Some(CableAccessSpec {
        max_recess_mm: 18.0,
        ..CableAccessSpec::usb_c_default()
    });
    definition
}

fn stab() -> PartDefinition {
    let mut def = definition("stab", "passive", None);
    def.courtyard = rectangle(-14., -3., 14., 3.).points;
    def.kicad_source = Some(KicadSource {
        source: "(footprint \"STAB_MX_2u\")".into(),
        format_version: 1,
    });
    def
}

fn occupy(doc: &ProjectDoc) -> KeepoutMap {
    let config = doc.mechanical.as_ref().unwrap();
    let mut map = KeepoutMap::from_configuration(config);
    for part in &doc.parts {
        let def = doc
            .definitions
            .iter()
            .find(|def| def.id == part.definition_id)
            .unwrap();
        crate::mechanical::keepouts::add_part(&mut map, config, part, def, false);
    }
    map
}

#[test]
fn keepout_entries_have_finite_z_extents() {
    use crate::mechanical::{
        MechanicalResolver, empty_assembly, part_geometry::collect_part_geometry_inner,
    };

    let mut doc = configured(
        vec![
            part_at("key", "mx", 10., 10.),
            part_at("stab", "stab", 25., 10.),
            part_at("controller", "nano", 40., 10.),
        ],
        vec![mx(), stab(), nano()],
    );
    let config = doc.mechanical.as_mut().unwrap();
    config.battery = Some(MechanicalBattery {
        at: Vec2 { x: 40.0, y: 40.0 },
        cable_exit: Vec2 { x: 57.0, y: 40.0 },
        size: Vec3 {
            x: 30.0,
            y: 20.0,
            z: 6.0,
        },
        cable_width: None,
        angle_deg: 0.0,
        recess_in_wedge: true,
        follow_underside: false,
        recess_in_floor: false,
        preset: None,
        placement: BatteryPlacement::Manual,
    });
    config.mounts.push(Mount {
        id: "boss".into(),
        at: Vec2 { x: 40.0, y: 20.0 },
        kind: MountKind::Boss,
        hole_diameter: 2.2,
        boss_diameter: Some(6.0),
        height: Some(3.0),
    });
    config.mounts.push(Mount {
        id: "hole".into(),
        kind: MountKind::Hole,
        height: None,
        ..config.mounts[0].clone()
    });
    let config = doc.mechanical.as_ref().unwrap();
    let contours = [rectangle(0., 0., 80., 60.)];
    let mut map = KeepoutMap::from_configuration(config);
    let mut resolver = MechanicalResolver {
        document: &doc,
        config,
        result: empty_assembly(doc.revision, &contours),
    };
    let geometry = collect_part_geometry_inner(
        &doc,
        config,
        &doc.boards[0],
        &contours,
        &mut map,
        Some(&mut resolver.result.plate_contours),
        &mut resolver.result.diagnostics,
        &mut resolver.result.generation_blocked,
    );
    for (owner, volume) in geometry.component_volumes {
        map.add_volume(&owner, KeepoutKind::ComponentBody, &volume, config);
    }
    let volume = CaseOpening {
        points: rectangle(0., 0., 10., 10.).points,
        z: 4.0,
        height: 4.0,
    };
    for (owner, kind) in [
        ("module", KeepoutKind::ModuleVolume),
        ("port", KeepoutKind::PortAccessCorridor),
        ("authored-body", KeepoutKind::ComponentBody),
    ] {
        map.add_volume(owner, kind, &volume, config);
    }
    for height in [0.0, -1.0, f64::INFINITY, f64::NAN] {
        map.add_volume(
            "invalid",
            KeepoutKind::ModuleVolume,
            &CaseOpening {
                height,
                ..volume.clone()
            },
            config,
        );
    }
    for entry in map.entries() {
        let (lo, hi) = entry.z_range;
        assert!(
            lo.is_finite() && hi.is_finite() && lo < hi,
            "{}",
            entry.owner
        );
        assert_ne!(entry.owner, "invalid");
    }
    for (owner, kind, z_range) in [
        ("key", KeepoutKind::SwitchCutout, (3.5, 5.0)),
        ("key", KeepoutKind::SwitchHousing, (-1.6, 5.0)),
        ("key", KeepoutKind::HotswapSocket, (-3.6, -1.6)),
        ("key", KeepoutKind::KeycapEnvelope, (5.0, 17.0)),
        ("stab", KeepoutKind::Stabilizer, (-9.6, 8.0)),
        ("controller", KeepoutKind::ComponentBody, (0.0, 4.8)),
        ("battery", KeepoutKind::BatteryAndCable, (-7.6, -1.6)),
        ("boss", KeepoutKind::ExistingHardware, (-4.6, -1.6)),
        ("hole", KeepoutKind::ExistingHardware, (-9.6, 8.0)),
        ("module", KeepoutKind::ModuleVolume, (4.0, 8.0)),
        ("port", KeepoutKind::PortAccessCorridor, (4.0, 8.0)),
        ("authored-body", KeepoutKind::ComponentBody, (4.0, 8.0)),
    ] {
        let entry = map
            .entries()
            .iter()
            .find(|entry| entry.owner == owner && entry.kind == kind);
        assert_eq!(
            entry.map(|entry| entry.z_range),
            Some(z_range),
            "{owner} {kind:?}"
        );
    }
}

#[test]
fn mounts_and_batteries_avoid_only_obstacles_in_their_z_slice() {
    use crate::mechanical::placement::{MountSearch, battery};

    let config = configuration("board");
    let contours = [rectangle(0., 0., 40., 28.)];
    let points = &contours[0].points;
    let at = Vec2 { x: 20.0, y: 14.0 };
    let mut map = KeepoutMap::from_configuration(&config);
    let searches_yield_mounts = |keepouts: &KeepoutMap, z_range| {
        !MountSearch {
            material: &contours,
            pcb: None,
            keepouts,
            clearance: config.clearance,
            rim_margin: config.clearance,
            upper_clearance: None,
        }
        .mounts_in_z_range(2.2, 3.0, 1, "boss-", z_range)
        .is_empty()
    };
    for (z, height, kind, mount_range, fits_mount, fits_battery) in [
        (
            4.0,
            4.0,
            KeepoutKind::PortAccessCorridor,
            (-6.0, -1.6),
            true,
            true,
        ),
        (
            -3.6,
            2.0,
            KeepoutKind::HotswapSocket,
            (-6.0, -1.6),
            false,
            true,
        ),
        (
            -12.0,
            10.4,
            KeepoutKind::ComponentBody,
            (-6.0, -1.6),
            false,
            false,
        ),
    ] {
        map.add_volume(
            "obstacle",
            kind,
            &CaseOpening {
                points: points.clone(),
                z,
                height,
            },
            &config,
        );
        let (lo, hi) = mount_range;
        assert_eq!(searches_yield_mounts(&map, mount_range), fits_mount);
        let placed = battery(&config, &contours, None, &map);
        assert_eq!(placed.is_some(), fits_battery);
        if kind == KeepoutKind::HotswapSocket {
            let cell = placed.expect("battery stacks below hotswap sockets");
            let env = crate::mechanical::part_geometry::battery_keepout(&cell, config.clearance);
            assert!(
                map.battery_ceiling_z(&env, points_bounds(&env), config.clearance)
                    .0
                    <= -3.6 - config.clearance + 1e-9
            );
        }
        assert_eq!(
            map.overlaps_in_z_range(points, points_bounds(points), lo, hi),
            !fits_mount
        );
        if kind == KeepoutKind::HotswapSocket {
            assert!(map.clear_circle_in_z_range(at, 2.0, lo, hi, &[KeepoutKind::HotswapSocket]));
        }
    }
    // The lower socket and a port ending at Z=8 both clear a boss starting at Z=8.
    assert!(searches_yield_mounts(&map, (8.0, 12.0)));
    assert!(!map.overlaps_in_z_range(points, points_bounds(points), 8.0 - 0.5e-6, 12.0));
    assert!(map.overlaps_in_z_range(points, points_bounds(points), 8.0 - 2.0e-6, 12.0));
}

fn assert_clear_mounts(mounts: &[&MountDetail<'_>], map: &KeepoutMap) {
    for mount in mounts {
        let radius = mount.boss.unwrap().diameter / 2.;
        for obstacle in map.entries() {
            assert!(
                obstacle.clears_circle(mount.at, radius),
                "{} intersects {:?} of {}",
                mount.id,
                obstacle.kind,
                obstacle.owner
            );
        }
    }
    for (index, mount) in mounts.iter().enumerate() {
        for other in &mounts[..index] {
            assert!(
                crate::geometry2d::distance(mount.at, other.at)
                    >= (mount.boss.unwrap().diameter + other.boss.unwrap().diameter) / 2.
            );
        }
    }
}

#[test]
fn edge_nano_has_a_through_wall_opening_with_clear_mounts_and_can_be_disabled() {
    let mut doc = configured(
        vec![
            part_at("mcu", "nano", 13., 31.),
            part_at("a", "mx", 36., 15.),
            part_at("b", "mx", 57., 15.),
            part_at("c", "mx", 36., 37.),
            part_at("d", "mx", 57., 37.),
        ],
        vec![mx(), nano()],
    );
    let pcb = [rectangle(0., 0., 73., 52.)];
    let assembly = crate::mechanical::resolve(&doc, &pcb);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let shell = body(&assembly, "bottom");
    let openings = body_openings(shell);
    let [opening] = openings.as_slice() else {
        panic!("expected the Nano connector opening");
    };
    assert!(opening.z >= shell.body.z.unwrap() + shell.body.thickness);
    assert!(
        opening
            .points
            .iter()
            .any(|&point| !inside_outline(point, &shell.contours))
    );
    assert!(
        opening
            .points
            .iter()
            .any(|&point| inside_outline(point, &shell.contours))
    );
    let mut map = occupy(&doc);
    map.add_volume(
        "usb",
        KeepoutKind::PortAccessCorridor,
        opening,
        doc.mechanical.as_ref().unwrap(),
    );
    assert!(assembly.suggested_mounts.is_empty());
    let prepared = prepare_body(shell);
    let details = BodyDetails::new(&prepared);
    let mounts: Vec<_> = details
        .regions
        .iter()
        .flat_map(|region| &region.mounts)
        .collect();
    assert_clear_mounts(&mounts, &map);

    doc.mechanical.as_mut().unwrap().openings = Some(vec![MechanicalOpening {
        id: "user-usb".into(),
        vertices: opening
            .points
            .iter()
            .enumerate()
            .map(|(index, &point)| MechanicalOpeningVertex {
                id: format!("v{index}"),
                point,
            })
            .collect(),
        z: opening.z,
        height: opening.height,
        next_vertex_identity: 0,
    }]);
    let user_opening = crate::mechanical::resolve(&doc, &pcb);
    assert_eq!(
        body_openings(body(&user_opening, "bottom")),
        std::slice::from_ref(opening)
    );

    doc.mechanical.as_mut().unwrap().openings = None;
    use crate::mechanical::change::{MechanicalChange, MechanicalEdit, MechanicalTarget};
    let mut edit = MechanicalEdit {
        target: MechanicalTarget::Board {
            board_id: "board".into(),
        },
        change: MechanicalChange::PartMounting(
            boardstudio_model::mechanical::change::PartMountingChange::SetAutoPortEnabled {
                part_id: "mcu".into(),
                enabled: false,
            },
        ),
        mounting_hole: None,
    };
    assert_eq!(
        serde_json::to_value(&edit.change).unwrap(),
        json!({"part-mounting": {"set-auto-port-enabled": {"partId": "mcu", "enabled": false}}})
    );
    crate::mechanical::edit::apply(&mut doc, &[], &edit).unwrap();
    let disabled = crate::mechanical::resolve(&doc, &pcb);
    assert!(body_openings(body(&disabled, "bottom")).is_empty());
    assert_eq!(
        doc.mechanical.as_ref().unwrap().disabled_auto_ports,
        ["mcu"]
    );
    edit.change = MechanicalChange::PartMounting(
        boardstudio_model::mechanical::change::PartMountingChange::SetAutoPortEnabled {
            part_id: "mcu".into(),
            enabled: true,
        },
    );
    crate::mechanical::edit::apply(&mut doc, &[], &edit).unwrap();
    let enabled = crate::mechanical::resolve(&doc, &pcb);
    assert_eq!(
        body_openings(body(&enabled, "bottom")),
        std::slice::from_ref(opening)
    );
}

#[test]
fn battery_search_uses_a_clear_void_when_the_center_is_occupied() {
    let mut controller = part_at("mcu", "nano", 45., 31.);
    controller.side = Side::Back;
    let mut doc = configured(
        vec![controller, part_at("key", "mx", 45., 41.)],
        vec![mx(), nano()],
    );
    doc.hardware = Some(hardware(vec![], HardwareTransport::Wireless));
    let pcb = [rectangle(0., 0., 90., 50.)];
    let config = doc.mechanical.as_ref().unwrap();
    let mut map = occupy(&doc);
    let wall = crate::mechanical::expanded_outline(&pcb, 2.4, doc.revision).unwrap();
    let mut floor = -4.1;
    assert_eq!(
        crate::mechanical::ports::openings(
            &doc,
            config,
            &wall,
            &mut floor,
            &mut map,
            &mut Vec::new(),
        )
        .len(),
        1
    );
    let battery = crate::mechanical::placement::battery(config, &pcb, None, &map).unwrap();
    assert!((battery.at.x - 45.).abs() >= 18.);
    let inputs = crate::mechanical::effective_inputs(
        &doc,
        &[BoardContours {
            board_id: "board".into(),
            contours: pcb.to_vec(),
        }],
        &crate::mechanical::MechanicalTarget::Board {
            board_id: "board".into(),
        },
    )
    .unwrap();
    assert_eq!(inputs.configuration.battery.as_ref(), Some(&battery));
    assert_eq!(inputs.configuration.battery_height(), battery.size.z);
    let envelope = crate::mechanical::part_geometry::battery_keepout(&battery, config.clearance);
    assert!(
        map.entries()
            .iter()
            .all(|entry| !entry.overlaps(&envelope, points_bounds(&envelope)))
    );
    let assembly = crate::mechanical::resolve(&doc, &pcb);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    assert!(
        assembly
            .stack
            .iter()
            .any(|layer| layer.id == "battery" && layer.thickness == battery.size.z)
    );
}

#[test]
fn staggered_tray_mounts_clear_switch_housing_sockets_stabilizer_and_diode() {
    let mut parts = Vec::new();
    for row in 0..5 {
        for column in 0..13 {
            parts.push(part_at(
                &format!("key-{row}-{column}"),
                "mx",
                17. + column as f64 * 19. + row as f64 * 1.75,
                14. + row as f64 * 20.,
            ));
        }
    }
    parts.push(part_at("stabilizer", "stab", 65., 106.));
    let mut diode = part_at("diode", "diode", 200., 106.);
    diode.side = Side::Back;
    parts.push(diode);
    let mut diode = definition("diode", "passive", None);
    diode.courtyard = rectangle(-2., -1., 2., 1.).points;
    let doc = configured(parts, vec![mx(), stab(), diode]);
    let pcb = [rectangle(0., 0., 271., 114.)];
    let assembly = crate::mechanical::resolve(&doc, &pcb);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let map = occupy(&doc);
    for kind in [
        KeepoutKind::SwitchHousing,
        KeepoutKind::HotswapSocket,
        KeepoutKind::Stabilizer,
        KeepoutKind::ComponentBody,
    ] {
        assert!(
            map.entries().iter().any(|entry| entry.kind == kind),
            "{kind:?}"
        );
    }
    let prepared = prepare_body(body(&assembly, "bottom"));
    let details = BodyDetails::new(&prepared);
    let mounts: Vec<_> = details
        .regions
        .iter()
        .flat_map(|region| &region.mounts)
        .collect();
    assert!(assembly.suggested_suspension_mounts.is_empty());
    assert!(
        mounts
            .iter()
            .all(|mount| !mount.id.starts_with("auto-suspension-"))
    );
    assert!(assembly.suggested_mounts.is_empty());
    assert_clear_mounts(&mounts, &map);
}

fn support_outline(support: &MechanicalGasketSupport) -> [Vec2; 4] {
    use crate::geometry2d::{add, scale};
    let corner = |end, depth| {
        add(
            support.at,
            add(
                scale(support.tangent, end * support.length / 2.),
                scale(support.normal, depth),
            ),
        )
    };
    [
        corner(-1., 0.5),
        corner(-1., support.width + 0.5),
        corner(1., support.width + 0.5),
        corner(1., 0.5),
    ]
}

#[test]
fn flipped_reverse_mount_nano_reflects_the_port_and_rejects_an_obstructed_exit() {
    let mut part = part_at("mcu", "nano", 16., 29.);
    part.pose.rotation = 30.;
    part.generator_parameters = Some(std::collections::BTreeMap::from([(
        "reverse_mount".into(),
        json!(true),
    )]));
    let mut doc = configured(vec![part], vec![nano()]);
    let pcb = vec![rectangle(-10., 0., 45., 54.)];
    let recessed = crate::mechanical::resolve(&doc, &pcb);
    assert!(
        recessed
            .diagnostics
            .iter()
            .any(|finding| finding.id == "mechanical:usb-recess-blocked:mcu"
                && finding.severity == Severity::Error)
    );
    doc.definitions[0] = deep_recess_nano(&doc.parts[0]);
    let first = crate::mechanical::resolve(&doc, &pcb);
    let opening = &body_openings(body(&first, "bottom"))[0];
    assert!(opening.z < -1.6);
    let mut flipped = doc.parts.clone();
    crate::mechanical::inputs::mirror_parts(&mut flipped, &doc, "board");
    doc.parts = flipped;
    let pcb = crate::mechanical::inputs::mirror_contours(pcb);
    let second = crate::mechanical::resolve(&doc, &pcb);
    let reflected = &body_openings(body(&second, "bottom"))[0];
    // The boot reaches the PCB face, while its center reflects above it.
    assert!(reflected.z <= 0. && reflected.z + reflected.height / 2.0 > 0.);
    assert!(opening.points.iter().all(|point| {
        reflected
            .points
            .iter()
            .any(|other| (point.x + other.x).abs() < 1e-7 && (point.y - other.y).abs() < 1e-7)
    }));

    // A switch across the same ray makes the otherwise reachable port unusable.
    let mut blocked = part_at("key", "mx", -3., 49.);
    blocked.side = Side::Back;
    doc.parts.push(blocked);
    doc.definitions.push(mx());
    doc.boards[0].part_ids.push("key".into());
    let blocked = crate::mechanical::resolve(&doc, &pcb);
    assert!(body_openings(body(&blocked, "bottom")).is_empty());
    assert!(blocked.diagnostics.iter().any(|finding| {
        finding.id == "mechanical:usb-obstructed:mcu"
            && finding.severity == Severity::Error
            && finding.target_ids == ["mcu"]
            && finding.message.contains("obstructed")
    }));
}

#[test]
fn automatic_ports_report_wall_reach_and_open_sides() {
    let mut doc = configured(vec![part_at("mcu", "nano", 30., 20.)], vec![nano()]);
    let pcb = [rectangle(0., 0., 90., 80.)];
    for (sheet, reason) in [(false, "18 mm"), (true, "no perimeter wall")] {
        if sheet {
            let processes = doc.mechanical.as_mut().unwrap().part_processes.as_mut();
            processes.unwrap()[0].method = PlateMethod::CutSheet;
        }
        let assembly = crate::mechanical::resolve(&doc, &pcb);
        assert!(body_openings(body(&assembly, "bottom")).is_empty());
        assert!(assembly.diagnostics.iter().any(|finding| {
            finding.id == "mechanical:auto-port-skipped:mcu"
                && finding.severity == Severity::Warning
                && finding.message.contains(reason)
        }));
    }
}

#[test]
fn outer_gasket_keeps_usb_access_through_the_final_split_shell() {
    let mut parts = Vec::new();
    for half in 0..2 {
        for row in 0..4 {
            for column in 0..5 {
                parts.push(part_at(
                    &format!("key-{half}-{row}-{column}"),
                    "mx",
                    12. + half as f64 * 169. + column as f64 * 19.,
                    12. + row as f64 * 19.,
                ));
            }
        }
    }
    let controller = part_at("mcu", "nano", 115., 66.);
    let definition = deep_recess_nano(&controller);
    parts.push(controller);
    let mut doc = configured(parts, vec![mx(), definition]);
    let config = doc.mechanical.as_mut().unwrap();
    config.architecture = EnclosureArchitecture::plate_tab_gasket_default();
    config.bottom_thickness = 3.0; // Leave a manufacturable floor under the captive nuts.
    let EnclosureArchitecture::Gasket { pad, .. } = &mut config.architecture else {
        unreachable!("plate-tab default is a gasket");
    };
    pad.length_mm = 20.;
    let pcb = [rectangle(0., 0., 127., 91.), rectangle(169., 0., 271., 91.)];
    let assembly = crate::mechanical::resolve(&doc, &pcb);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let shell = body(&assembly, "bottom");
    let openings = body_openings(shell);
    let port = openings
        .iter()
        .find(|opening| {
            // Downward gasket travel takes the boot below the PCB top.
            opening.z < 0.
                && opening.z + opening.height > 0.
                && opening
                    .points
                    .iter()
                    .any(|&point| !inside_outline(point, &shell.contours))
        })
        .expect("USB opening crosses the final gasket wall");
    let mut map = occupy(&doc);
    map.add_volume(
        "usb",
        KeepoutKind::PortAccessCorridor,
        port,
        doc.mechanical.as_ref().unwrap(),
    );
    assert!(!assembly.gasket_supports.is_empty());
    for support in &assembly.gasket_supports {
        let points = support_outline(support);
        assert!(
            map.entries()
                .iter()
                .all(|entry| !entry.overlaps(&points, points_bounds(&points)))
        );
    }
}

#[test]
fn internal_default_hardware_follows_the_retainer_process() {
    let mut doc = configured(vec![part_at("key", "mx", 60., 42.)], vec![mx()]);
    let config = doc.mechanical.as_mut().unwrap();
    config.architecture = EnclosureArchitecture::plate_tab_gasket_default();
    let pcb = [rectangle(0., 0., 120., 84.)];
    for (profile, seat, insert) in [
        (ManufacturingProcessProfile::Jlc3dpFdm, "insert:", true),
        (ManufacturingProcessProfile::Jlc3dpSla, "tap:", false),
        (ManufacturingProcessProfile::JlcCncMetal, "tap:", false),
    ] {
        use crate::mechanical::{MechanicalChange, MechanicalEdit, MechanicalTarget, edit};
        edit::apply(
            &mut doc,
            &[],
            &MechanicalEdit {
                target: MechanicalTarget::Board {
                    board_id: "board".into(),
                },
                change: MechanicalChange::Process(
                    boardstudio_model::mechanical::change::ProcessChange::SetPreset {
                        part_id: "plate".into(),
                        profile,
                    },
                ),
                mounting_hole: None,
            },
        )
        .unwrap();
        let architecture = &doc.mechanical.as_ref().unwrap().architecture;
        let spec = crate::mechanical::gasket::shared::GasketSpec::of(architecture).unwrap();
        let installation = &spec.closure.screw_hardware().unwrap().installation;
        assert_eq!(
            *installation,
            if insert {
                InsertInstallation::HeatSet
            } else {
                InsertInstallation::Tapped
            }
        );
        let assembly = crate::mechanical::resolve(&doc, &pcb);
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        assert_eq!(
            assembly.diagnostics.iter().any(|finding| {
                finding.id == "mechanical:gasket-sla-tap" && finding.severity == Severity::Warning
            }),
            profile == ManufacturingProcessProfile::Jlc3dpSla
        );
        let top_case = body(&assembly, "top-case");
        assert_eq!(top_case.body.role, BodyRole::TopCase);
        assert!(BodyDetails::read_features(&top_case.body).any(|detail| {
            matches!(&detail.kind, crate::case::readers::OpFeatureKind::RoundSeat { .. } if detail.id.starts_with(seat))
        }));
        assert_eq!(
            assembly
                .generated_hardware
                .iter()
                .any(|part| part.id.starts_with("insert:")),
            insert
        );
    }
}

#[test]
fn automatic_battery_uses_free_underside_between_dense_switches() {
    let pcb = [rectangle(0., 0., 92., 92.)];
    // Full 4x4 soldered switch grid leaves no underside zone free of switch pins.
    let mut dense_solder = Vec::new();
    for row in 0..4 {
        for column in 0..4 {
            dense_solder.push(part_at(
                &format!("key-{row}-{column}"),
                "mx",
                17. + column as f64 * 19.05,
                17. + row as f64 * 19.05,
            ));
        }
    }
    let solder_switch = generator_definition("mx", "ceoloide/switch_mx", json!({"hotswap": false}));
    let mut full_doc = configured(dense_solder, vec![solder_switch]);
    full_doc.hardware = Some(hardware(vec![], HardwareTransport::Wireless));
    let full_config = full_doc.mechanical.as_ref().unwrap();
    let full_map = occupy(&full_doc);
    let stacked = crate::mechanical::placement::battery(full_config, &pcb, None, &full_map)
        .expect("dense switch board stacks battery beneath switch pins");
    let stacked_env =
        crate::mechanical::part_geometry::battery_keepout(&stacked, full_config.clearance);
    assert!(
        full_map
            .battery_ceiling_z(
                &stacked_env,
                points_bounds(&stacked_env),
                full_config.clearance
            )
            .0
            < -full_config.pcb_thickness - 2.0,
        "stacked battery must drop below soldered switch pins"
    );

    for hotswap in [false, true] {
        let mut parts = Vec::new();
        for row in 0..4 {
            for column in 0..4 {
                // The center two positions bound a clear underside space free of
                // pins/sockets while their neighboring upper housings remain.
                if row == 2 && (1..=2).contains(&column) {
                    continue;
                }
                parts.push(part_at(
                    &format!("key-{row}-{column}"),
                    "mx",
                    17. + column as f64 * 19.05,
                    17. + row as f64 * 19.05,
                ));
            }
        }
        let mut diode = part_at("diode", "diode", 22., 45.);
        diode.side = Side::Back;
        parts.push(diode);
        let mut diode = definition("diode", "passive", None);
        diode.courtyard = rectangle(-4., -2., 4., 2.).points;
        let switch = generator_definition("mx", "ceoloide/switch_mx", json!({"hotswap": hotswap}));
        let mut doc = configured(parts, vec![switch, diode]);
        doc.hardware = Some(hardware(vec![], HardwareTransport::Wireless));
        let config = doc.mechanical.as_ref().unwrap();
        let map = occupy(&doc);
        let battery = crate::mechanical::placement::battery(config, &pcb, None, &map).unwrap();
        let envelope =
            crate::mechanical::part_geometry::battery_keepout(&battery, config.clearance);
        assert!(map.entries().iter().any(|entry| {
            entry.kind == KeepoutKind::SwitchHousing && overlaps(&entry.points, &envelope)
        }));
        assert!(
            map.entries()
                .iter()
                .filter(|entry| entry.z_range.1 <= -config.pcb_thickness + 1e-6)
                .all(|entry| { !overlaps(&entry.points, &envelope) })
        );
    }
}

#[test]
fn side_switch_is_blocked_by_switch_housing_while_reverse_usb_passes_underneath() {
    let pcb = [rectangle(0., 0., 80., 60.)];
    let mut key = part_at("key", "mx", 52., 52.);
    key.pose.rotation = 180.;
    let mut parts = vec![
        key,
        part_at("pwr", "pwr", 40., 52.),
        part_at("mcu", "mcu", 52., 40.),
    ];
    parts[1].side = Side::Front;
    parts[2].side = Side::Front;
    let switch = generator_definition("mx", "ceoloide/switch_mx", json!({}));
    let pwr = generator_definition("pwr", "ceoloide/power_switch_smd_side", json!({}));
    let mcu = generator_definition(
        "mcu",
        "ceoloide/mcu_nice_nano",
        json!({"reverse_mount": true}),
    );
    let mut doc = configured(parts, vec![switch, pwr, mcu]);
    let config = doc.mechanical.as_mut().unwrap();
    config.bottom_foam_thickness = 0.0;
    let assembly = crate::mechanical::resolve(&doc, &pcb);
    assert!(
        !assembly
            .diagnostics
            .iter()
            .any(|finding| finding.id == "mechanical:port-skipped:mcu"),
        "reverse-mounted PcbBottom port should clear front switch housing: {:?}",
        assembly.diagnostics
    );
    assert_eq!(body_openings(body(&assembly, "bottom")).len(), 1);
    assert!(assembly.diagnostics.iter().any(|finding| {
        finding.id == "mechanical:auto-port-skipped:pwr" && finding.severity == Severity::Warning
    }));
}

#[test]
fn auto_tray_finds_inter_switch_standoffs_on_standard_ortho_mx_hotswap_matrix() {
    use crate::mechanical::{MechanicalTarget, inputs::effective_document, resolve};
    let mut catalogue_mx = catalogue_definition("ceoloide/switch_mx");
    catalogue_mx.models = None;
    let mut parts = Vec::new();
    for row in 0..5 {
        for column in 0..6 {
            parts.push(part_at(
                &format!("key-{row}-{column}"),
                &catalogue_mx.id,
                column as f64 * 19.05,
                row as f64 * 19.05,
            ));
        }
    }
    let mut doc = switch_document(parts, vec![catalogue_mx]);
    doc.mechanical = None;
    let target = MechanicalTarget::Board {
        board_id: "board".into(),
    };
    let (effective, contours) = effective_document(&doc, &target).unwrap();
    let assembly = resolve(&effective, &contours);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    assert_eq!(
        assembly.suggested_suspension_mounts.len(),
        4,
        "expected 4 tray standoffs on 5x6 MX hotswap matrix, got {:?} ({:?})",
        assembly.suggested_suspension_mounts,
        assembly.diagnostics
    );
    assert!(
        !assembly
            .diagnostics
            .iter()
            .any(|finding| finding.id == "mechanical:mounts"),
        "unexpected missing-mounts warning: {:?}",
        assembly.diagnostics
    );
    assert!(
        assembly.suggested_mounts.is_empty(),
        "monolithic tray must not propose shell closure mounts: {:?}",
        assembly.suggested_mounts
    );
    for closure in assembly
        .suggested_mounts
        .iter()
        .map(|closure| &closure.mount)
    {
        let boss_r = closure.boss_diameter.unwrap() / 2.0;
        let edge_dist = contours
            .iter()
            .map(|ring| crate::mechanical::keepouts::edge_distance(&ring.points, closure.at))
            .fold(f64::INFINITY, f64::min);
        if inside_outline(closure.at, &contours) {
            assert!(
                edge_dist >= boss_r + 0.4 + 0.79,
                "inside closure {:?} lacks 0.8 mm PCB FR-4 edge web: edge_dist={edge_dist}, boss_r={boss_r}",
                closure.at
            );
        } else {
            assert!(
                edge_dist >= boss_r + 0.4 - 1e-6,
                "rim closure {:?} intersects PCB edge: edge_dist={edge_dist}, boss_r={boss_r}",
                closure.at
            );
        }
    }
}

fn split_tray_document(profile: Option<TrayProfile>) -> (ProjectDoc, Vec<Contour>) {
    let mut parts = Vec::new();
    for (half, dx) in [("left", 0.0), ("right", 70.0)] {
        for row in 0..3 {
            for column in 0..2 {
                parts.push(part_at(
                    &format!("{half}-key-{row}-{column}"),
                    "mx",
                    dx + 20.5 + column as f64 * 19.05,
                    20.0 + row as f64 * 19.05,
                ));
            }
        }
    }
    let mut doc = configured(parts, vec![mx()]);
    doc.mechanical_auto = true;
    doc.mechanical.as_mut().unwrap().architecture = EnclosureArchitecture::Tray {
        profile: profile.unwrap_or_default(),
        rim_height_mm: None,
    };
    let contours = vec![rectangle(0., 0., 60., 90.), rectangle(70., 0., 130., 90.)];
    (doc, contours)
}

fn triangle_area(a: Vec2, b: Vec2, c: Vec2) -> f64 {
    ((b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y)).abs() / 2.0
}

fn suspension_per_half(assembly: &MechanicalAssembly) -> [Vec<&Mount>; 2] {
    [
        assembly
            .suggested_suspension_mounts
            .iter()
            .filter(|mount| mount.id.starts_with("auto-suspension-0-"))
            .collect(),
        assembly
            .suggested_suspension_mounts
            .iter()
            .filter(|mount| mount.id.starts_with("auto-suspension-1-"))
            .collect(),
    ]
}

#[track_caller]
fn assert_plate_captive_inside_tray<'a>(
    assembly: &'a MechanicalAssembly,
    config: &MechanicalConfiguration,
) -> (&'a CaseIR, &'a CaseIR) {
    let tray = body(assembly, "bottom");
    let plate = body(assembly, "plate");
    let shell: Vec<_> = tray.contours.iter().filter(|c| !c.hole).collect();
    for ring in plate.contours.iter().filter(|c| !c.hole) {
        for point in &ring.points {
            assert!(inside_outline(*point, &tray.contours));
            let gap = shell
                .iter()
                .map(|outer| edge_distance(&outer.points, *point))
                .fold(f64::INFINITY, f64::min);
            assert!(
                gap >= config.wall_thickness + config.clearance - 1e-6,
                "plate point {point:?} is inside the tray wall band (gap {gap})"
            );
        }
    }
    assert_eq!(
        plate
            .body
            .ops
            .iter()
            .filter(|op| op.id().starts_with("hole:") || op.id().starts_with("boss:"))
            .count(),
        0
    );
    (tray, plate)
}

#[test]
fn recessed_tray_gives_each_half_its_own_captive_standoffs_and_raised_rim() {
    let (doc, contours) = split_tray_document(None);
    let assembly = crate::mechanical::resolve(&doc, &contours);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    // Each half independently receives 3-4 non-collinear floor posts.
    for (half, mounts) in suspension_per_half(&assembly).iter().enumerate() {
        assert!(
            (3..=4).contains(&mounts.len()),
            "half {half} has {} standoffs: {:?}",
            mounts.len(),
            mounts.iter().map(|mount| mount.at).collect::<Vec<_>>(),
        );
        let mut spread = 0.0f64;
        for (i, a) in mounts.iter().enumerate() {
            for b in &mounts[i + 1..] {
                for c in &mounts[mounts.iter().position(|m| m.id == b.id).unwrap() + 1..] {
                    spread = spread.max(triangle_area(a.at, b.at, c.at));
                }
            }
        }
        assert!(spread > 1.0, "half {half} standoffs are collinear");
    }
    let config = doc.mechanical.as_ref().unwrap();
    let (tray, plate) = assert_plate_captive_inside_tray(&assembly, config);
    let rim_top = tray.body.extrude_z_span().unwrap().1;
    assert!(
        rim_top >= 7.5,
        "recessed rim must frame the keycaps, got {rim_top}"
    );
    assert!((rim_top - 8.0).abs() < 1e-6, "default rim top is +8.0");
    // No closure joint drills through the captive plate: the plate carries no
    // mounts, while the tray floor carries suspension and bottom-only bosses.
    assert!(
        BodyDetails::new(&prepare_body(tray))
            .regions
            .iter()
            .flat_map(|region| &region.mounts)
            .all(|mount| mount.boss.is_some())
    );
    // Every standoff has a matching PCB drill and a coaxial plate driver hole.
    for mount in &assembly.suggested_suspension_mounts {
        assert!(
            assembly
                .pcb_mount_requirements
                .iter()
                .any(|req| req.id == mount.id && (req.drill_diameter - 2.2).abs() < 1e-9),
            "missing Ø2.2 PCB drill for {}",
            mount.id
        );
        assert!(
            plate.contours.iter().filter(|c| c.hole).any(|hole| hole
                .points
                .iter()
                .all(|p| crate::geometry2d::distance(*p, mount.at) < 2.3)),
            "missing driver-access hole above {} at {:?}",
            mount.id,
            mount.at
        );
    }
    // An explicit rim height overrides the +8.0 default.
    let (mut tall, _) = split_tray_document(Some(TrayProfile::Recessed));
    tall.mechanical.as_mut().unwrap().architecture = EnclosureArchitecture::Tray {
        profile: TrayProfile::Recessed,
        rim_height_mm: Some(9.0),
    };
    let assembly = crate::mechanical::resolve(&tall, &contours);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let tray = body(&assembly, "bottom");
    let rim_top = tray.body.extrude_z_span().unwrap().1;
    assert!((rim_top - 9.0).abs() < 1e-6);
}

#[test]
fn low_profile_tray_keeps_the_plate_captive_below_a_lower_rim() {
    let (doc, contours) = split_tray_document(Some(TrayProfile::LowProfile));
    let assembly = crate::mechanical::resolve(&doc, &contours);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let (tray, _) = assert_plate_captive_inside_tray(&assembly, doc.mechanical.as_ref().unwrap());
    let rim_top = tray.body.extrude_z_span().unwrap().1;
    assert!(
        (4.5..=5.0).contains(&rim_top),
        "low-profile rim must sit at +4.5..+5.0, got {rim_top}"
    );
    for (half, mounts) in suspension_per_half(&assembly).iter().enumerate() {
        assert!((3..=4).contains(&mounts.len()), "half {half}");
    }
}

#[test]
fn automatic_battery_centers_inside_split_half_with_wall_clearance_and_prefers_controller_half() {
    use crate::mechanical::placement::battery;

    let left_half = rectangle(-100.0, -40.0, -20.0, 40.0);
    let right_half = rectangle(20.0, -40.0, 100.0, 40.0);
    let contours = [left_half.clone(), right_half.clone()];

    // Symmetric split with MX switches on both halves and controller ONLY on the
    // right half: must land comfortably inside the right half (near its controller
    // and well clear of the inner gap edge at x = 20).
    let mut parts = Vec::new();
    for half_x in [-85.0, 35.0] {
        for col in 0..3 {
            for row in 0..3 {
                parts.push(part_at(
                    &format!("sw-{half_x}-{col}-{row}"),
                    "mx",
                    half_x + col as f64 * 19.05,
                    -20.0 + row as f64 * 19.05,
                ));
            }
        }
    }
    parts.push(part_at("mcu-right", "nano", 34.0, 15.0));
    let mut doc = configured(parts, vec![mx(), nano()]);
    doc.hardware = Some(hardware(vec![], HardwareTransport::Wireless));
    let config = doc.mechanical.as_ref().unwrap();
    let map = occupy(&doc);
    let placed = battery(config, &contours, None, &map).expect("battery fits in split half");
    assert!(
        placed.at.x > 20.0,
        "battery must prefer the controller-bearing right half, got {:?}",
        placed.at
    );
    let edge_clear = edge_distance(&right_half.points, placed.at);
    let min_possible = placed.size.x.min(placed.size.y) / 2.0 + config.clearance.max(0.5);
    assert!(
        edge_clear >= min_possible + 2.5,
        "battery must keep comfortable wall clearance rather than hugging the split gap: edge_clear={edge_clear}, min={min_possible}, at={:?}",
        placed.at
    );
}

fn rotated_band(angle_deg: f64, center: Vec2, long: f64, short: f64) -> Contour {
    let (sin, cos) = angle_deg.to_radians().sin_cos();
    let corners = [
        (-long / 2.0, -short / 2.0),
        (long / 2.0, -short / 2.0),
        (long / 2.0, short / 2.0),
        (-long / 2.0, short / 2.0),
    ];
    Contour {
        hole: false,
        points: corners
            .iter()
            .map(|&(x, y)| Vec2 {
                x: center.x + x * cos - y * sin,
                y: center.y + x * sin + y * cos,
            })
            .collect(),
    }
}

fn cell_fit(long: f64, short: f64) -> crate::mechanical::placement::BatteryFit {
    crate::mechanical::placement::BatteryFit {
        size: Vec3 {
            x: long,
            y: short,
            z: 6.0,
        },
        cable_width: Some(2.0),
        near: None,
        preferred_angle_deg: None,
        recess_in_wedge: true,
        follow_underside: false,
        recess_in_floor: false,
    }
}

#[test]
fn angled_outline_auto_places_the_cell_at_the_dominant_edge_angle() {
    use crate::mechanical::placement::{battery_fit, candidate_battery_angles};

    let config = configuration("board");
    let map = KeepoutMap::from_configuration(&config);
    let band = [rotated_band(30.0, Vec2 { x: 60.0, y: 60.0 }, 90.0, 24.0)];
    let fit = cell_fit(30.0, 20.0);
    let candidates = candidate_battery_angles(&band, &fit);
    assert!(
        candidates.iter().any(|angle| (angle - 30.0).abs() < 1e-6),
        "dominant edge angle 30 must be a candidate: {candidates:?}"
    );
    let placed = battery_fit(&config, &band, None, &map, &fit)
        .expect("a 30 × 20 cell fits the 30° band only when it rotates with it");
    assert!(
        (placed.angle_deg - 30.0).abs() < 1e-6,
        "placed at {}°, expected 30°",
        placed.angle_deg
    );
    assert!(crate::geometry2d::polygon_within_contours(
        &crate::mechanical::battery_keepout(&placed, config.clearance),
        &band
    ));
}

#[test]
fn flat_board_keeps_the_axis_aligned_placement() {
    use crate::mechanical::placement::battery_fit;

    let config = configuration("board");
    let map = KeepoutMap::from_configuration(&config);
    let contours = [rectangle(0.0, 0.0, 120.0, 80.0)];
    let placed = battery_fit(&config, &contours, None, &map, &cell_fit(30.0, 20.0))
        .expect("the flat board fits the cell");
    assert_eq!(placed.angle_deg, 0.0);
}

#[test]
fn wedged_board_prefers_the_rear_spot_with_more_wedge_gain() {
    use crate::mechanical::SlopedUnderside;
    use crate::mechanical::placement::battery_fit;

    let mut config = configuration("board");
    config.exterior_profile.typing_angle_deg = 6.0;
    assert!(SlopedUnderside::supports_wedge_recess(&config));
    let map = KeepoutMap::from_configuration(&config);
    let contours = [rectangle(0.0, 0.0, 90.0, 60.0)];
    let placed = battery_fit(&config, &contours, None, &map, &cell_fit(30.0, 20.0))
        .expect("the wedged board fits the cell");
    assert_eq!(
        placed.angle_deg, 0.0,
        "the axis-aligned rear spot wins the wedge tie-break"
    );
    assert!(
        placed.at.y > 30.0,
        "the rear half drops further into the wedge: {:?}",
        placed.at
    );
}

#[test]
fn tented_board_auto_placement_prefers_the_deep_side() {
    use crate::mechanical::SlopedUnderside;
    use crate::mechanical::placement::battery_fit;

    for (tenting, deep_positive) in [(10.0, true), (-10.0, false)] {
        let mut config = configuration("board");
        config.exterior_profile.tenting_angle_deg = tenting;
        assert!(SlopedUnderside::supports_wedge_recess(&config));
        let map = KeepoutMap::from_configuration(&config);
        let contours = [rectangle(0.0, 0.0, 120.0, 60.0)];
        let placed = battery_fit(&config, &contours, None, &map, &cell_fit(20.0, 20.0))
            .expect("the tented board fits the cell");
        assert_eq!(
            placed.at.x > 60.0,
            deep_positive,
            "tenting {tenting}° must floor toward its deep side, placed at {:?}",
            placed.at
        );
    }
}

#[test]
fn follow_underside_keeps_the_choice_and_scores_the_sloped_pocket() {
    use crate::mechanical::SlopedUnderside;
    use crate::mechanical::placement::battery_fit;

    let mut config = configuration("board");
    config.exterior_profile.typing_angle_deg = 6.0;
    config.battery = Some(MechanicalBattery {
        at: Vec2 { x: 0.0, y: 0.0 },
        cable_exit: Vec2 { x: 0.0, y: 0.0 },
        size: Vec3 {
            x: 20.0,
            y: 20.0,
            z: 6.0,
        },
        cable_width: Some(2.0),
        angle_deg: 0.0,
        recess_in_wedge: true,
        follow_underside: true,
        recess_in_floor: false,
        preset: None,
        placement: BatteryPlacement::Manual,
    });
    assert!(SlopedUnderside::supports_wedge_recess(&config));
    let map = KeepoutMap::from_configuration(&config);
    let contours = [rectangle(0.0, 0.0, 90.0, 60.0)];
    let placed = battery_fit(&config, &contours, None, &map, &cell_fit(20.0, 20.0))
        .expect("the sloped board fits the cell");
    assert!(placed.follow_underside, "placement carries the choice");
    assert!(
        placed.at.y > 30.0,
        "the rear wedge drop wins the sloped floor score: {:?}",
        placed.at
    );
    // A following pocket gains more than a level pocket at the same spot.
    let (lo, hi) = crate::geometry2d::contour_bounds(&contours);
    let sloped = SlopedUnderside::from_tilt_angles(6.0, 0.0, lo, hi, 0.0).expect("typing wedge");
    let points = crate::mechanical::part_geometry::battery_keepout(&placed, config.clearance);
    assert!(
        sloped.sloped_battery_wedge_gain(&placed, config.bottom_thickness)
            > sloped.wedge_gain_for_polygon(&points, config.bottom_thickness)
    );
}

#[test]
fn battery_fit_finds_tight_centerline_slot_and_prefers_hotswap_over_pin_depth() {
    use crate::mechanical::placement::{BatteryFit, battery_fit};

    // Part A: 31.2 mm wide bay for a 30x20x6 cell with an obstacle at center.y=30
    // so only the centerline x=15.6 fits away from y=30 (off the 1.25 mm step grid).
    let narrow = [rectangle(0.0, 0.0, 31.2, 60.0)];
    let config = configuration("board");
    let mut map = KeepoutMap::from_configuration(&config);
    map.add_volume(
        "center-blocker",
        KeepoutKind::ComponentBody,
        &CaseOpening {
            points: rectangle(10.0, 27.0, 21.0, 33.0).points,
            z: -10.0,
            height: 10.0,
        },
        &config,
    );
    let fit = BatteryFit {
        size: Vec3 {
            x: 30.0,
            y: 20.0,
            z: 6.0,
        },
        cable_width: Some(2.0),
        near: None,
        preferred_angle_deg: None,
        recess_in_wedge: true,
        follow_underside: false,
        recess_in_floor: false,
    };
    let placed = battery_fit(&config, &narrow, None, &map, &fit)
        .expect("centerline injection must find the exact-fit 31.2 mm slot");
    assert!((placed.at.x - 15.6).abs() < 1e-6, "got {:?}", placed.at);

    // Part B: board covered with soldered pins (-4.1) on the closer left side and
    // hotswap sockets (-3.6) on the right side: must choose the shallower hotswap ceiling.
    let wide = [rectangle(0.0, 0.0, 120.0, 60.0)];
    let mut mixed_map = KeepoutMap::from_configuration(&config);
    mixed_map.add_with_z(
        "solder-pins",
        KeepoutKind::SwitchPin,
        rectangle(0.0, 0.0, 75.0, 60.0).points,
        (-4.1, -1.6),
    );
    mixed_map.add_with_z(
        "hotswap-sockets",
        KeepoutKind::HotswapSocket,
        rectangle(75.0, 0.0, 120.0, 60.0).points,
        (-3.6, -1.6),
    );
    let placed = battery_fit(&config, &wide, None, &mixed_map, &fit)
        .expect("battery fits below hotswap sockets");
    assert!(
        placed.at.x > 75.0,
        "must prefer shallower hotswap zone over deeper solder-pin zone: {:?}",
        placed.at
    );
}
