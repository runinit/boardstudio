use super::*;
use crate::geometry2d::inside_outline;
use crate::test_support::{
    assert_close, configuration, definition, part_at, rectangle, switch_document,
};
use serde_json::json;

/// Port cuts on a body as `(ring, z_min, z_max)` triples in op order.
fn cuts(body: &CaseIR) -> Vec<(&ExactRing, f64, f64)> {
    body.body
        .ops
        .iter()
        .filter_map(|op| match op {
            BodyOp::SubtractPrism {
                ring,
                z_min,
                z_max,
                semantic: Some(FeatureSemantic::PortCutout),
                ..
            } => Some((ring, *z_min, *z_max)),
            _ => None,
        })
        .collect()
}

/// Sampled vertices of a line-only cut ring (drops the closing vertex).
fn ring_points(ring: &ExactRing) -> Vec<Vec2> {
    let mut points = vec![ring.start];
    for segment in &ring.segments {
        match segment {
            RingSegment::Line { end } => points.push(*end),
            RingSegment::Arc { .. } => panic!("expected line-only ring in {ring:?}"),
        }
    }
    points.pop();
    points
}

fn auto_port(part_id: &str, opening: CaseOpening) -> AutoPort {
    AutoPort {
        part_id: part_id.into(),
        max_reach: MAX_REACH,
        corner_radius: 0.0,
        opening,
        cable: None,
    }
}

fn walled_body(
    id: &str,
    role: BodyRole,
    z: f64,
    wall_height: Option<f64>,
    thickness: f64,
) -> CaseIR {
    let contours = vec![rectangle(-10.0, -10.0, 10.0, 10.0)];
    let z_max = z + thickness + wall_height.unwrap_or(0.0);
    let ops = if z_max > z {
        crate::case::grouped_extrude_ops(&contours, id, "shell-stock", z, z_max).unwrap()
    } else {
        Vec::new()
    };
    CaseIR {
        revision: 7,
        body: CaseBody {
            id: id.into(),
            name: id.into(),
            role,
            z: Some(z),
            thickness,
            ops,
            board_id: "board".into(),
            ..CaseBody::default()
        },
        contours,
    }
}

/// A port corridor from the connector (y = -5) through the wall (y = 10),
/// spanning z = [1.5, 6.0].
fn seam_port() -> CaseOpening {
    CaseOpening {
        points: vec![
            Vec2 { x: -5.0, y: -5.0 },
            Vec2 { x: -5.0, y: 10.05 },
            Vec2 { x: 5.0, y: 10.05 },
            Vec2 { x: 5.0, y: -5.0 },
        ],
        z: 1.5,
        height: 4.5,
    }
}

fn insert_body() -> CaseIR {
    let mut slot = walled_body("usb-insert", BodyRole::PortInsert, 0.0, None, 0.0);
    slot.body.z = None;
    slot.body.ops.clear();
    slot.contours = Vec::new();
    slot
}

fn insert_spec() -> PortInsertSpec {
    PortInsertSpec {
        id: "usb-insert".into(),
        port_id: "mcu".into(),
        width: 14.0,
        height: 4.5,
        depth: 3.0,
    }
}

#[test]
fn legacy_fallback_resolves_known_sources_without_metadata() {
    let plain = definition("resistor", "passive", None);
    let part = part_at("mcu", "nano", 13.0, 31.0);
    assert!(spec(&part, &plain).is_none());

    // Saved v9 definitions omit `port_interfaces` and fall back to the footprints
    // registry. Pin every registry port source and its per-source geometry/corner
    // radius (notably `ceoloide/reset_switch_smd_side` exiting +Y at y=2.75 vs
    // `infused-kim/switch_reset` exiting +X at x=2.1).
    for (source, params, label, at, out, width, bottom, height, corner_radius) in [
        (
            "ceoloide/mcu_nice_nano",
            json!({}),
            "USB-C",
            (-0.127, 18.034),
            (0.0, 1.0),
            10.0,
            1.5,
            4.5,
            1.5,
        ),
        (
            "ceoloide/mcu_supermini_nrf52840",
            json!({}),
            "USB-C",
            (-0.127, 17.20),
            (0.0, 1.0),
            10.0,
            1.5,
            4.5,
            1.5,
        ),
        (
            "ceoloide/mcu_promicro",
            json!({}),
            "USB",
            (0.0, 16.51),
            (0.0, 1.0),
            9.0,
            1.5,
            4.5,
            1.2,
        ),
        (
            "ceoloide/trrs_pj320a",
            json!({}),
            "TRRS",
            (0.0, 2.0),
            (0.0, 1.0),
            6.5,
            0.0,
            6.5,
            3.25,
        ),
        (
            "ceoloide/trrs_pj320a",
            json!({"reversible": true}),
            "TRRS",
            (1.15, 2.0),
            (0.0, 1.0),
            6.5,
            0.0,
            6.5,
            3.25,
        ),
        (
            "ceoloide/trrs_pj320a",
            json!({"reversible": true, "symmetric": true}),
            "TRRS",
            (0.0, 2.0),
            (0.0, 1.0),
            6.5,
            0.0,
            6.5,
            3.25,
        ),
        (
            "ceoloide/power_switch_smd_side",
            json!({}),
            "Power switch",
            (2.845, 0.0),
            (1.0, 0.0),
            7.0,
            0.0,
            2.5,
            0.5,
        ),
        (
            "ceoloide/reset_switch_smd_side",
            json!({}),
            "Reset switch",
            (0.0, 2.75),
            (0.0, 1.0),
            4.0,
            0.0,
            2.2,
            0.5,
        ),
        (
            "infused-kim/switch_power",
            json!({}),
            "Power switch",
            (2.845, 0.0),
            (1.0, 0.0),
            7.0,
            0.0,
            2.5,
            0.5,
        ),
        (
            "infused-kim/switch_reset",
            json!({}),
            "Reset switch",
            (2.1, 0.0),
            (1.0, 0.0),
            4.0,
            0.0,
            2.2,
            0.5,
        ),
    ] {
        let def = definition("part-def", "connector", Some((source, params)));
        assert!(def.port_interfaces.is_empty());
        let part = part_at("part", "part-def", 13.0, 31.0);
        let resolved = spec(&part, &def).unwrap_or_else(|| panic!("missing fallback for {source}"));
        assert_eq!(resolved.label, label, "{source}");
        assert_close(resolved.at.x, at.0);
        assert_close(resolved.at.y, at.1);
        assert_close(resolved.out.x, out.0);
        assert_close(resolved.out.y, out.1);
        assert_close(resolved.width, width);
        assert_close(resolved.bottom, bottom);
        assert_close(resolved.height, height);
        assert_close(resolved.corner_radius, corner_radius);
        assert_eq!(resolved.max_reach, MAX_REACH);
    }
}

#[test]
fn mcu_usb_c_standoff_uses_the_effective_mounting_face() {
    let nano = crate::generators::catalogue()
        .unwrap()
        .into_iter()
        .find(|definition| definition.id == "generator:ceoloide/mcu_nice_nano")
        .unwrap();
    let [interface] = nano.port_interfaces.as_slice() else {
        panic!("nice!nano must declare its USB-C port");
    };
    // Bundled MCU USB settles exactly to the 13.35 x 7.5 mm finished
    // overmold (centered on the receptacle center 3.75 => 0.0..7.5) with no
    // duplicate fit pad; the stack seam (`z_offset`) still positions it until
    // `ResolvedPartMount` lands.
    let (swept_width, swept_bottom, swept_height) = access::swept_dimensions(
        interface.width,
        interface.z_bottom,
        interface.height,
        Some(CableAccessSpec::usb_c_default()),
    );
    assert_close(swept_width, 13.35);
    assert_close(swept_bottom, 0.0);
    assert_close(swept_height, 7.5);
    let mut config = configuration("board");
    config.architecture = EnclosureArchitecture::Tray {
        profile: TrayProfile::Recessed,
        rim_height_mm: Some(14.0),
    };
    let wall = [rectangle(0.0, 0.0, 73.0, 52.0)];
    for (socket, standoff) in [
        (SocketKind::Direct, 0.0),
        (SocketKind::MillMaxLow, 2.5),
        (SocketKind::PinHeader, 5.0),
    ] {
        for (side, reverse, back) in [
            (Side::Front, false, false),
            (Side::Back, false, true),
            (Side::Front, true, true),
            (Side::Back, true, false),
        ] {
            let mut mcu = part_at("mcu", &nano.id, 36.0, 30.0);
            mcu.side = side;
            mcu.set_socket_kind(Some(socket));
            mcu.generator_parameters = Some([("reverse_mount".into(), json!(reverse))].into());
            let doc = switch_document(vec![mcu], vec![nano.clone()]);
            let mut floor = -4.1;
            let mut map = KeepoutMap::from_configuration(&config);
            let mut findings = Vec::new();
            let ports = openings(&doc, &config, &wall, &mut floor, &mut map, &mut findings);
            assert!(findings.is_empty(), "{socket:?}, {back}: {findings:?}");
            let [port] = ports.as_slice() else {
                panic!("expected one USB-C access opening");
            };
            assert!(port.cable.is_some(), "bundled MCU USB must sweep cable");
            let bottom = if back {
                -(config.pcb_thickness + standoff + swept_bottom + swept_height)
            } else {
                standoff + swept_bottom
            };
            // Finished overmold: no duplicate clearance pad on USB.
            assert_close(port.opening.z, bottom);
            assert_close(port.opening.height, swept_height);
            assert_close(port.corner_radius, 0.0);
            let (lo, hi) = points_bounds(&port.opening.points);
            assert_close(hi.x - lo.x, swept_width);
        }
    }
}

#[test]
fn declared_interfaces_win_over_the_generator_table() {
    let mut definition = definition(
        "nano",
        "controller",
        Some(("ceoloide/mcu_nice_nano", json!({}))),
    );
    definition.port_interfaces = vec![PortInterface {
        cable_access: None,
        id: "usb-c".into(),
        label: "USB-C".into(),
        at: Vec2 { x: 3.0, y: 4.0 },
        out: Vec2 { x: 0.0, y: 1.0 },
        width: 10.0,
        z_bottom: 1.5,
        height: 4.5,
        corner_radius: 1.5,
        max_reach: None,
    }];
    let part = part_at("mcu", "nano", 13.0, 31.0);
    let resolved = spec(&part, &definition).unwrap();
    assert_eq!(resolved.label, "USB-C");
    assert_close(resolved.at.x, 3.0);
    assert_close(resolved.at.y, 4.0);
}

#[test]
fn custom_definitions_without_generators_get_automatic_ports() {
    let mut definition = definition("usb-c", "connector", None);
    definition.port_interfaces = vec![PortInterface {
        cable_access: None,
        id: "usb-c".into(),
        label: "USB-C".into(),
        at: Vec2 { x: 0.0, y: 16.51 },
        out: Vec2 { x: 0.0, y: 1.0 },
        width: 9.0,
        z_bottom: 1.5,
        height: 4.5,
        corner_radius: 1.2,
        max_reach: None,
    }];
    let doc = switch_document(vec![part_at("jack", "usb-c", 36.0, 30.0)], vec![definition]);
    let candidates: Vec<_> = auto_port_candidates(&doc, "board").collect();
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].0.id, "jack");
    assert_eq!(candidates[0].1, "USB-C");

    let config = configuration("board");
    let wall = vec![rectangle(0.0, 0.0, 73.0, 52.0)];
    let mut floor = -4.1;
    let mut map = KeepoutMap::from_configuration(&config);
    let mut findings = Vec::new();
    let ports = openings(&doc, &config, &wall, &mut floor, &mut map, &mut findings);
    assert!(findings.is_empty(), "{findings:?}");
    assert_eq!(ports.len(), 1);
    let opening = &ports[0].opening;
    assert_close(opening.z, 1.3);
    assert_close(opening.height, 4.9);
    assert!(
        opening
            .points
            .iter()
            .any(|&point| !inside_outline(point, &wall))
    );
    assert!(
        opening
            .points
            .iter()
            .any(|&point| inside_outline(point, &wall))
    );
}

#[test]
fn live_trrs_flags_shift_the_declared_barrel() {
    let trrs = |parameters: serde_json::Value| {
        let mut definition = definition(
            "trrs",
            "connector",
            Some(("ceoloide/trrs_pj320a", parameters)),
        );
        definition.port_interfaces = vec![PortInterface {
            cable_access: None,
            id: "trrs".into(),
            label: "TRRS".into(),
            at: Vec2 { x: 0.0, y: 2.0 },
            out: Vec2 { x: 0.0, y: 1.0 },
            width: 6.5,
            z_bottom: 0.0,
            height: 6.5,
            corner_radius: 3.25,
            max_reach: None,
        }];
        definition
    };
    let part = part_at("jack", "trrs", 0.0, 0.0);
    // Catalogue-default metadata says x = 0, but live reversible
    // parameters stagger the barrel exactly like the footprint renderer.
    let staggered = trrs(json!({"reversible": true}));
    assert_close(spec(&part, &staggered).unwrap().at.x, 1.15);
    let symmetric = trrs(json!({"reversible": true, "symmetric": true}));
    assert_close(spec(&part, &symmetric).unwrap().at.x, 0.0);
    let plain = trrs(json!({}));
    assert_close(spec(&part, &plain).unwrap().at.x, 0.0);
}

#[test]
fn daughterboard_presets_share_the_unified_usb_c_envelope() {
    for preset in [
        DaughterboardPreset::UnifiedC3,
        DaughterboardPreset::UnifiedS1,
        DaughterboardPreset::UnifiedC5,
        DaughterboardPreset::Custom,
    ] {
        let interface = daughterboard_port_interface(&DaughterboardSpec {
            id: "db".into(),
            preset,
            width: 36.0,
            depth: 20.0,
            thickness: 1.6,
            offset: Vec2 { x: 4.0, y: -2.0 },
        });
        assert_eq!(interface.id, "db:usb-c");
        assert_eq!(interface.label, "USB-C");
        assert_close(interface.at.x, 4.0);
        assert_close(interface.at.y, 8.0);
        assert_close(interface.out.x, 0.0);
        assert_close(interface.out.y, 1.0);
        assert_eq!(interface.width, 12.0);
        assert_eq!(interface.height, 6.5);
        assert_eq!(interface.corner_radius, 1.5);
        assert_eq!(interface.max_reach, None);
    }
}

#[test]
fn seam_ports_split_across_two_bodies_with_exact_clips() {
    // bottom: z=-4, thickness=2, wall_height=5.5 => top = -4 + 2 + 5.5 = 3.5.
    // top-case: z=3.5, thickness=2, wall_height=5.5 => top = 11.0.
    let mut bodies = vec![
        walled_body("bottom", BodyRole::BottomCase, -4.0, Some(5.5), 2.0),
        walled_body("top-case", BodyRole::TopCase, 3.5, Some(5.5), 2.0),
        // Soft elements never take wall cutouts even when Z-overlapping.
        walled_body("foam", BodyRole::Foam, -4.0, None, 15.0),
    ];
    let mut findings = Vec::new();
    apply_ports(
        &mut bodies,
        &[auto_port("mcu", seam_port())],
        &[],
        &[],
        &configuration("board"),
        &mut findings,
    );
    assert!(findings.is_empty(), "{findings:?}");
    let bottom = cuts(&bodies[0]);
    assert_eq!(bottom.len(), 1);
    assert_eq!(bottom[0].1, 1.5);
    assert_eq!(bottom[0].2, 3.5);
    assert_eq!(ring_points(bottom[0].0), seam_port().points);
    let top = cuts(&bodies[1]);
    assert_eq!(top.len(), 1);
    assert_eq!(top[0].1, 3.5);
    assert_eq!(top[0].2, 6.0);
    assert!(cuts(&bodies[2]).is_empty());
}

#[test]
fn seam_ports_split_across_three_stacked_layers() {
    // bottom: [-4, 2.5] (z=-4, t=2, wall=4.5); mid: [2.5, 4.5] (Plate); top: [4.5, 11.0]
    let mid = walled_body("middle-frame", BodyRole::MidLayer, 2.5, None, 2.0);
    let mut bodies = vec![
        walled_body("bottom", BodyRole::BottomCase, -4.0, Some(4.5), 2.0),
        mid,
        walled_body("top-case", BodyRole::TopCase, 4.5, Some(4.5), 2.0),
    ];
    let mut findings = Vec::new();
    apply_ports(
        &mut bodies,
        &[auto_port("mcu", seam_port())],
        &[],
        &[],
        &configuration("board"),
        &mut findings,
    );
    assert!(findings.is_empty(), "{findings:?}");
    let spans: Vec<(f64, f64)> = bodies
        .iter()
        .map(|body| {
            let body_cuts = cuts(body);
            let [cut] = body_cuts.as_slice() else {
                panic!("expected one clipped cut per layer");
            };
            (cut.1, cut.2 - cut.1)
        })
        .collect();
    assert_eq!(spans, vec![(1.5, 1.0), (2.5, 2.0), (4.5, 1.5)]);
}

#[test]
fn single_body_ports_are_cut_directly_without_pre_population() {
    let mut bodies = vec![walled_body(
        "bottom",
        BodyRole::BottomCase,
        -4.0,
        Some(15.0),
        2.0,
    )];
    let mut findings = Vec::new();
    apply_ports(
        &mut bodies,
        &[auto_port("mcu", seam_port())],
        &[],
        &[],
        &configuration("board"),
        &mut findings,
    );
    assert!(findings.is_empty(), "{findings:?}");
    let port_cuts = cuts(&bodies[0]);
    let [cut] = port_cuts.as_slice() else {
        panic!("expected one direct cut");
    };
    assert_eq!((cut.1, cut.2), (1.5, 6.0));
}

#[test]
fn degenerate_ports_do_not_split() {
    let mut bodies = vec![
        walled_body("bottom", BodyRole::BottomCase, -4.0, Some(5.5), 2.0),
        walled_body("top-case", BodyRole::TopCase, 3.5, Some(5.5), 2.0),
    ];
    let mut triangle = seam_port();
    triangle.points.pop();
    let mut findings = Vec::new();
    apply_ports(
        &mut bodies,
        &[auto_port("mcu", triangle)],
        &[],
        &[],
        &configuration("board"),
        &mut findings,
    );
    assert!(bodies.iter().all(|body| cuts(body).is_empty()));
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].id, "mechanical:auto-port-skipped:mcu");
}

#[test]
fn unreachable_ports_warn_and_cut_nothing() {
    let mut bodies = vec![
        walled_body("bottom", BodyRole::BottomCase, -4.0, Some(5.5), 2.0),
        walled_body("top-case", BodyRole::TopCase, 3.5, Some(5.5), 2.0),
    ];
    let short = AutoPort {
        part_id: "mcu".into(),
        max_reach: 0.5,
        corner_radius: 0.0,
        opening: seam_port(),
        cable: None,
    };
    let mut findings = Vec::new();
    apply_ports(
        &mut bodies,
        &[short],
        &[],
        &[],
        &configuration("board"),
        &mut findings,
    );
    assert!(bodies.iter().all(|body| cuts(body).is_empty()));
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].id, "mechanical:auto-port-skipped:mcu");
    assert!(findings[0].message.contains("0.5 mm"));
}

#[test]
fn repeated_ports_do_not_double_cut() {
    let mut bodies = vec![
        walled_body("bottom", BodyRole::BottomCase, -4.0, Some(5.5), 2.0),
        walled_body("top-case", BodyRole::TopCase, 3.5, Some(5.5), 2.0),
    ];
    let config = configuration("board");
    let mut findings = Vec::new();
    for _ in 0..2 {
        apply_ports(
            &mut bodies,
            &[auto_port("mcu", seam_port())],
            &[],
            &[],
            &config,
            &mut findings,
        );
    }
    assert!(findings.is_empty(), "{findings:?}");
    assert_eq!(cuts(&bodies[0]).len(), 1);
    assert_eq!(cuts(&bodies[1]).len(), 1);
}

#[test]
fn inserts_widen_the_pocket_and_settle_the_insert_body() {
    let mut bodies = vec![
        walled_body("bottom", BodyRole::BottomCase, -4.0, Some(5.5), 2.0),
        walled_body("top-case", BodyRole::TopCase, 3.5, Some(5.5), 2.0),
        insert_body(),
    ];
    let mut findings = Vec::new();
    apply_ports(
        &mut bodies,
        &[auto_port("mcu", seam_port())],
        &[],
        &[insert_spec()],
        &configuration("board"),
        &mut findings,
    );
    assert!(findings.is_empty(), "{findings:?}");
    for body in &bodies[..2] {
        let body_cuts = cuts(body);
        let [cut] = body_cuts.as_slice() else {
            panic!("expected one pocket per body");
        };
        let points = ring_points(cut.0);
        let xs: Vec<f64> = points.iter().map(|point| point.x).collect();
        assert_close(xs.iter().cloned().fold(f64::INFINITY, f64::min), -7.0);
        assert_close(xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max), 7.0);
    }
    // The Z spans stay the exact body overlaps; the plug crosses the seam.
    assert_eq!(cuts(&bodies[0])[0].2 - cuts(&bodies[0])[0].1, 2.0);
    assert_eq!(cuts(&bodies[1])[0].2 - cuts(&bodies[1])[0].1, 2.5);
    let slot = &bodies[2];
    assert_eq!(slot.body.z, Some(1.5));
    assert_eq!(slot.body.thickness, 4.5);
    let pts = &slot.contours[0].points;
    assert_eq!(pts.len(), 4);
    // Verify non-degenerate polygon area (width * depth = 14 * 3 = 42 mm²)
    // and outer face anchored flush with the y = 10.0 wall.
    let area: f64 = (0..pts.len())
        .map(|i| {
            let a = pts[i];
            let b = pts[(i + 1) % pts.len()];
            a.x * b.y - b.x * a.y
        })
        .sum::<f64>()
        .abs()
        * 0.5;
    assert_close(area, 42.0);
    let (lo, hi) = points_bounds(pts);
    assert_close(lo.x, -7.0);
    assert_close(hi.x, 7.0);
    assert_close(lo.y, 7.0);
    assert_close(hi.y, 10.0);
    // The settled plug is a real solid carried as an `Extrude` op, with a
    // through-aperture slot (the 10 mm cable corridor) so the cable passes
    // between the remaining 2 mm side cheeks.
    let [
        BodyOp::Extrude {
            z_min,
            z_max,
            holes,
            ..
        },
        BodyOp::SubtractPrism {
            ring,
            z_min: cut_lo,
            z_max: cut_hi,
            semantic: Some(FeatureSemantic::PortCutout),
            ..
        },
    ] = &slot.body.ops[..]
    else {
        panic!(
            "expected insert extrusion plus aperture, got {:?}",
            slot.body.ops
        );
    };
    assert_eq!((*z_min, *z_max), (1.5, 6.0));
    assert!(holes.is_empty());
    assert_eq!((*cut_lo, *cut_hi), (1.5, 6.0));
    let aperture = ring_points(ring);
    let (alo, ahi) = points_bounds(&aperture);
    assert_close(ahi.x - alo.x, 10.0);
    assert_close(alo.x, -5.0);
    assert_close(ahi.x, 5.0);
    // Full-depth slot plus through-wall breakthrough on both faces.
    assert_close(alo.y, 7.0 - THROUGH_WALL);
    assert_close(ahi.y, 10.0 + THROUGH_WALL);
}

#[test]
fn oversize_inserts_warn_but_still_cut_pockets() {
    let mut bodies = vec![
        walled_body("bottom", BodyRole::BottomCase, -4.0, Some(5.5), 2.0),
        walled_body("top-case", BodyRole::TopCase, 3.5, Some(5.5), 2.0),
        insert_body(),
    ];
    let tall = PortInsertSpec {
        height: 7.5,
        ..insert_spec()
    };
    let mut findings = Vec::new();
    apply_ports(
        &mut bodies,
        &[auto_port("mcu", seam_port())],
        &[],
        &[tall],
        &configuration("board"),
        &mut findings,
    );
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].id, "mechanical:port-insert-misfit:usb-insert");
    assert_eq!(findings[0].severity, Severity::Warning);
    assert_eq!(cuts(&bodies[0]).len(), 1);
    assert_eq!(bodies[2].body.thickness, 7.5);
    assert_eq!(bodies[2].body.z, Some(0.0));
}

#[test]
fn invalid_inserts_keep_exact_pockets() {
    let mut bodies = vec![
        walled_body("bottom", BodyRole::BottomCase, -4.0, Some(5.5), 2.0),
        walled_body("top-case", BodyRole::TopCase, 3.5, Some(5.5), 2.0),
        insert_body(),
    ];
    let broken = PortInsertSpec {
        width: 0.0,
        ..insert_spec()
    };
    let mut findings = Vec::new();
    apply_ports(
        &mut bodies,
        &[auto_port("mcu", seam_port())],
        &[],
        &[broken],
        &configuration("board"),
        &mut findings,
    );
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].id, "mechanical:port-insert-invalid:usb-insert");
    assert_eq!(ring_points(cuts(&bodies[0])[0].0), seam_port().points);
    assert!(bodies[2].contours.is_empty());
    assert!(cuts(&bodies[2]).is_empty());
}

#[test]
fn missing_insert_bodies_warn() {
    let mut bodies = vec![
        walled_body("bottom", BodyRole::BottomCase, -4.0, Some(5.5), 2.0),
        walled_body("top-case", BodyRole::TopCase, 3.5, Some(5.5), 2.0),
    ];
    let mut findings = Vec::new();
    apply_ports(
        &mut bodies,
        &[auto_port("mcu", seam_port())],
        &[],
        &[insert_spec()],
        &configuration("board"),
        &mut findings,
    );
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].id, "mechanical:port-insert-missing:usb-insert");
    // The housing pockets are still widened without the solid.
    let xs: Vec<f64> = ring_points(cuts(&bodies[0])[0].0)
        .iter()
        .map(|point| point.x)
        .collect();
    assert_close(xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max), 7.0);
}

/// A port corridor entirely inside the top body (z >= 3.5), like `seam_port`
/// shifted up so it no longer straddles the seam.
fn top_body_port(z: f64, height: f64) -> CaseOpening {
    CaseOpening {
        z,
        height,
        ..seam_port()
    }
}

fn top_port_housing() -> Vec<CaseIR> {
    vec![
        walled_body("bottom", BodyRole::BottomCase, -4.0, Some(5.5), 2.0),
        walled_body("top-case", BodyRole::TopCase, 3.5, Some(5.5), 2.0),
    ]
}

#[test]
fn apply_ports_merges_a_single_body_port_a_film_above_the_seam_into_the_seam() {
    // Port bottom 0.1 mm above the top body's base (the parting seam) would
    // leave an unprintable 0.1 mm floor; the cut extends to the seam instead.
    let mut bodies = top_port_housing();
    let mut findings = Vec::new();
    apply_ports(
        &mut bodies,
        &[auto_port("mcu", top_body_port(3.6, 4.0))],
        &[],
        &[],
        &configuration("board"),
        &mut findings,
    );
    assert!(findings.is_empty(), "{findings:?}");
    let port_cuts = cuts(&bodies[1]);
    let [cut] = port_cuts.as_slice() else {
        panic!("expected one snapped cut");
    };
    assert_close(cut.1, 3.5);
    assert_close(cut.2 - cut.1, 4.1);
    assert!(cuts(&bodies[0]).is_empty());
}

#[test]
fn apply_ports_merges_a_single_body_port_a_film_below_the_top_face_into_it() {
    // Top body spans 3.5..11.0; a port ending 0.1 mm below its top merges up.
    let mut bodies = top_port_housing();
    let mut findings = Vec::new();
    apply_ports(
        &mut bodies,
        &[auto_port("mcu", top_body_port(6.9, 4.0))],
        &[],
        &[],
        &configuration("board"),
        &mut findings,
    );
    assert!(findings.is_empty(), "{findings:?}");
    let port_cuts = cuts(&bodies[1]);
    let [cut] = port_cuts.as_slice() else {
        panic!("expected one snapped cut");
    };
    assert_close(cut.1, 6.9);
    assert_close(cut.2 - cut.1, 4.1);
}

#[test]
fn apply_ports_keeps_a_single_body_port_with_a_printable_floor() {
    // A 1.0 mm floor above the seam is printable stock, not a film.
    let mut bodies = top_port_housing();
    let mut findings = Vec::new();
    apply_ports(
        &mut bodies,
        &[auto_port("mcu", top_body_port(4.5, 4.0))],
        &[],
        &[],
        &configuration("board"),
        &mut findings,
    );
    assert!(findings.is_empty(), "{findings:?}");
    let port_cuts = cuts(&bodies[1]);
    let [cut] = port_cuts.as_slice() else {
        panic!("expected one unsnapped cut");
    };
    assert_close(cut.1, 4.5);
    assert_close(cut.2 - cut.1, 4.0);
}

#[test]
fn apply_ports_snaps_each_port_at_the_same_height_independently() {
    // A second port cut at the same z span elsewhere in the body gets its own
    // snapped cut: every port snaps independently now that cuts are emitted
    // directly instead of adjusting shared pre-populated openings.
    let mut other = top_body_port(3.6, 4.0);
    for point in &mut other.points {
        point.x += 4.0;
    }
    let mut bodies = top_port_housing();
    let mut findings = Vec::new();
    apply_ports(
        &mut bodies,
        &[
            auto_port("mcu", top_body_port(3.6, 4.0)),
            auto_port("aux", other),
        ],
        &[],
        &[],
        &configuration("board"),
        &mut findings,
    );
    assert!(findings.is_empty(), "{findings:?}");
    let port_cuts = cuts(&bodies[1]);
    assert_eq!(port_cuts.len(), 2);
    for cut in port_cuts {
        assert_close(cut.1, 3.5);
        assert_close(cut.2 - cut.1, 4.1);
    }
}

#[test]
fn attachment_port_a_film_above_the_seam_merges_into_the_seam() {
    // Attachment ports (daughterboard USB-C corridors) take the same snap as
    // automatic ports instead of leaving a 0.1 mm floor above the seam.
    let mut bodies = top_port_housing();
    let extra = vec![auto_port("daughterboard-usb", top_body_port(3.6, 4.0))];
    let mut findings = Vec::new();
    apply_ports(
        &mut bodies,
        &[],
        &extra,
        &[],
        &configuration("board"),
        &mut findings,
    );
    assert!(findings.is_empty(), "{findings:?}");
    let port_cuts = cuts(&bodies[1]);
    let cut = port_cuts.last().unwrap();
    assert_close(cut.1, 3.5);
    assert_close(cut.2 - cut.1, 4.1);
}

#[test]
fn invalid_declared_port_interfaces_are_skipped_and_out_is_normalized() {
    let mut bad_def = definition("bad-usb", "connector", None);
    bad_def.port_interfaces = vec![
        PortInterface {
            cable_access: None,
            id: "nan-height".into(),
            label: "Broken".into(),
            at: Vec2 { x: 0.0, y: 10.0 },
            out: Vec2 { x: 0.0, y: 1.0 },
            width: 9.0,
            z_bottom: 1.0,
            height: f64::NAN,
            corner_radius: 0.0,
            max_reach: None,
        },
        PortInterface {
            cable_access: None,
            id: "scaled-out".into(),
            label: "USB-C".into(),
            at: Vec2 { x: 0.0, y: 10.0 },
            out: Vec2 { x: 0.0, y: 2.0 },
            width: 9.0,
            z_bottom: 1.0,
            height: 4.0,
            corner_radius: 0.0,
            max_reach: None,
        },
    ];
    let mut invalid_cable = bad_def.port_interfaces[1].clone();
    invalid_cable.id = "invalid-cable".into();
    invalid_cable.cable_access = Some(CableAccessSpec {
        plug_nose_width_mm: 20.0,
        ..CableAccessSpec::usb_c_default()
    });
    bad_def.port_interfaces.push(invalid_cable);
    let doc = switch_document(vec![part_at("jack", "bad-usb", 36.0, 30.0)], vec![bad_def]);
    let config = configuration("board");
    let wall = vec![rectangle(0.0, 0.0, 73.0, 52.0)];
    let mut floor = -4.1;
    let mut map = KeepoutMap::from_configuration(&config);
    let mut findings = Vec::new();
    let ports = openings(&doc, &config, &wall, &mut floor, &mut map, &mut findings);
    assert_eq!(findings.len(), 2);
    assert!(
        findings
            .iter()
            .all(|finding| finding.id == "mechanical:auto-port-skipped:jack")
    );
    assert_eq!(ports.len(), 1);
    // Width must not be doubled by non-unit `out=(0, 2)`.
    let (lo, hi) = points_bounds(&ports[0].opening.points);
    assert_close(hi.x - lo.x, 9.0 + 2.0 * config.clearance.max(0.2));
}

#[test]
fn gasket_board_usb_port_sweeps_vertically_preserves_corner_radius_and_allows_upper_wall_ports() {
    let mut usb_def = definition("usb", "connector", None);
    usb_def.port_interfaces = vec![PortInterface {
        cable_access: None,
        id: "usb-c".into(),
        label: "USB-C".into(),
        at: Vec2 { x: 0.0, y: 10.0 },
        out: Vec2 { x: 0.0, y: 1.0 },
        width: 9.0,
        z_bottom: 1.5,
        height: 3.5,
        corner_radius: 1.25,
        max_reach: None,
    }];
    let doc = switch_document(vec![part_at("mcu", "usb", 36.0, 30.0)], vec![usb_def]);
    let mut config = configuration("board");
    config.architecture = EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Pcb,
        plate_mode: PlateMode::Plated,
        compression: GasketCompressionSpec {
            free_thickness_mm: 2.0,
            preload_ratio: 0.15,
            downward_travel_mm: 0.40,
            upward_travel_mm: 0.25,
            tolerance_mm: 0.10,
            max_compression_ratio: 0.50,
            lateral_clearance_mm: 0.50,
            hard_stop_clearance_mm: 0.40,
        },
        closure: CaseClosureSpec::default_screws(),
        tuning: GasketTuningSpec::default(),
        pad: GasketPadSpec::default(),
        two_piece: None,
    };
    let wall = vec![rectangle(0.0, 0.0, 73.0, 52.0)];
    let mut floor = -4.85;
    let mut map = KeepoutMap::from_configuration(&config);
    let mut findings = Vec::new();
    let ports = openings(&doc, &config, &wall, &mut floor, &mut map, &mut findings);
    assert!(findings.is_empty(), "{findings:?}");
    assert_eq!(ports.len(), 1);
    assert_close(ports[0].corner_radius, 1.25);
    // Nominal 1.5..5.0 expanded by 0.50 fit + 0.40 down + 0.10 tol below, and 0.50 fit + 0.25 up + 0.10 tol above.
    assert_close(ports[0].opening.z, 1.5 - 0.50 - 0.40 - 0.10);
    assert_close(
        ports[0].opening.z + ports[0].opening.height,
        5.0 + 0.50 + 0.25 + 0.10,
    );

    // Upper-wall port above plate_to_pcb (z_bottom = 4.2) must NOT be skipped on +8.0 mm Recessed Tray.
    let mut high_def = definition("high-port", "connector", None);
    high_def.port_interfaces = vec![PortInterface {
        cable_access: None,
        id: "aux".into(),
        label: "Aux".into(),
        at: Vec2 { x: 0.0, y: 10.0 },
        out: Vec2 { x: 0.0, y: 1.0 },
        width: 6.0,
        z_bottom: 4.2,
        height: 2.0,
        corner_radius: 0.5,
        max_reach: None,
    }];
    let high_doc = switch_document(
        vec![part_at("aux", "high-port", 36.0, 30.0)],
        vec![high_def],
    );
    let mut tray_cfg = configuration("board");
    tray_cfg.architecture = EnclosureArchitecture::Tray {
        profile: TrayProfile::Recessed,
        rim_height_mm: None,
    };
    let mut tray_floor = -4.6;
    let mut tray_map = KeepoutMap::from_configuration(&tray_cfg);
    let mut tray_findings = Vec::new();
    let tray_ports = openings(
        &high_doc,
        &tray_cfg,
        &wall,
        &mut tray_floor,
        &mut tray_map,
        &mut tray_findings,
    );
    assert!(tray_findings.is_empty(), "{tray_findings:?}");
    assert_eq!(tray_ports.len(), 1);
    assert_close(tray_ports[0].corner_radius, 0.5);
}

// The bundled STEP model and the cable sweep both start without a socket.
#[test]
fn unset_socket_uses_the_bare_board_datum_for_usb_access() {
    assert_eq!(SocketKind::Direct.standoff_height_mm(), 0.0);
    assert_eq!(SocketKind::MillMaxLow.standoff_height_mm(), 2.5);
    assert_eq!(SocketKind::PinHeader.standoff_height_mm(), 5.0);
    for source in ["ceoloide/mcu_nice_nano", "ceoloide/mcu_supermini_nrf52840"] {
        let def = definition("mcu-def", "controller", Some((source, json!({}))));
        let part = part_at("mcu", "mcu-def", 36.0, 30.0);
        let doc = switch_document(vec![part.clone()], vec![def]);
        let definitions: std::collections::HashMap<&str, &PartDefinition> = doc
            .definitions
            .iter()
            .map(|definition| (definition.id.as_str(), definition))
            .collect();
        let offset =
            crate::mechanical::clearance::part_z_offset_mm(&doc, "board", &part, &definitions)
                .unwrap();
        assert_eq!(offset, 0.0, "{source} unset socket datum");
        let mut config = configuration("board");
        config.architecture = EnclosureArchitecture::Tray {
            profile: TrayProfile::Recessed,
            rim_height_mm: Some(14.0),
        };
        let wall = [rectangle(0.0, 0.0, 73.0, 52.0)];
        let mut floor = -4.1;
        let mut map = KeepoutMap::from_configuration(&config);
        let mut findings = Vec::new();
        let ports = openings(&doc, &config, &wall, &mut floor, &mut map, &mut findings);
        assert!(findings.is_empty(), "{source}: {findings:?}");
        assert_eq!(ports.len(), 1, "{source} one USB-C opening");
        // Finished overmold centered on 3.75 gives exactly 0.0..7.5 mm; no
        // duplicate clearance pad on USB.
        assert_close(ports[0].opening.z, 0.0);
        assert_close(ports[0].opening.height, 7.5);
    }
}

// Wave 1 inversion: bundled MCU USB-C corridors settle exactly to the
// 13.35 x 7.5 mm finished overmold (USB-IF 12.35 x 6.5 + 0.5/side, already
// including clearance) centered on the receptacle center; only gasket travel
// grows it. The declarative spec stays the receptacle datum; the opening
// proves the boot seats through actual outputs.
#[test]
fn wave1_usb_c_corridor_sweeps_the_overmold_default() {
    for source in ["ceoloide/mcu_nice_nano", "ceoloide/mcu_supermini_nrf52840"] {
        let def = definition("mcu-def", "controller", Some((source, json!({}))));
        let part = part_at("mcu", "mcu-def", 36.0, 30.0);
        let resolved = spec(&part, &def).unwrap_or_else(|| panic!("missing {source} spec"));
        assert_close(resolved.width, 10.0);
        assert_close(resolved.bottom, 1.5);
        assert_close(resolved.height, 4.5);
        assert!(
            resolved.cable.is_some(),
            "{source} bundled MCU USB must resolve cable access"
        );
        let doc = switch_document(vec![part], vec![def]);
        let config = configuration("board");
        let wall = [rectangle(0.0, 0.0, 73.0, 52.0)];
        let mut floor = -4.1;
        let mut map = KeepoutMap::from_configuration(&config);
        let mut findings = Vec::new();
        let ports = openings(&doc, &config, &wall, &mut floor, &mut map, &mut findings);
        assert!(findings.is_empty(), "{source}: {findings:?}");
        assert_eq!(ports.len(), 1);
        assert!(
            ports[0].cable.is_some(),
            "{source} swept port must carry cable"
        );
        let opening = &ports[0].opening;
        let (lo, hi) = crate::geometry2d::points_bounds(&opening.points);
        let width = hi.x - lo.x;
        // Exactly the finished 13.35 x 7.5 overmold; rectangular (no pinch).
        assert_close(width, 13.35);
        assert_close(opening.height, 7.5);
        assert_close(opening.z, 0.0);
        assert_close(ports[0].corner_radius, 0.0);
        assert!(
            width >= 13.35 - 1e-9,
            "{source} width {width} must cover the 13.35 mm overmold default"
        );
        assert!(
            opening.height >= 7.5 - 1e-9,
            "{source} height {} must cover the 7.5 mm overmold default",
            opening.height
        );
    }
}

// Wave 1 inversion (Lane B): thin-film elimination runs independently on every
// straddled body. A seam-straddling port ending 0.3 mm below the top face now
// snaps to that face in the split case exactly as the single-body path does,
// leaving an intentional open-top notch instead of an unprintable film.
#[test]
fn wave1_multibody_seam_split_snaps_thin_film_per_body() {
    let mut port = seam_port();
    port.z = 1.5;
    port.height = 9.2;
    let mut two = vec![
        walled_body("bottom", BodyRole::BottomCase, -4.0, Some(5.5), 2.0),
        walled_body("top-case", BodyRole::TopCase, 3.5, Some(5.5), 2.0),
    ];
    let mut findings = Vec::new();
    apply_ports(
        &mut two,
        &[auto_port("mcu", port.clone())],
        &[],
        &[],
        &configuration("board"),
        &mut findings,
    );
    assert!(findings.is_empty(), "{findings:?}");
    let bottom = cuts(&two[0]);
    assert_eq!(bottom.len(), 1);
    assert_eq!((bottom[0].1, bottom[0].2), (1.5, 3.5));
    let top = cuts(&two[1]);
    assert_eq!(top.len(), 1);
    assert_eq!((top[0].1, top[0].2), (3.5, 11.0));
    let mut one = vec![walled_body(
        "bottom",
        BodyRole::BottomCase,
        -4.0,
        Some(13.0),
        2.0,
    )];
    let mut findings = Vec::new();
    apply_ports(
        &mut one,
        &[auto_port("mcu", port)],
        &[],
        &[],
        &configuration("board"),
        &mut findings,
    );
    assert!(findings.is_empty(), "{findings:?}");
    let single = cuts(&one[0]);
    assert_eq!(single.len(), 1);
    assert_eq!((single[0].1, single[0].2), (1.5, 11.0));
}

// Wave 2 inversion (Lane C): the Sandwich upper bezel is adjustable with one
// unified elevation across `battery_fit`, `datums::enclosure_top`, and port
// validation (plate_bottom 3.5 + plate 1.5 + bezel 3.0 = 8.0 on every path).
// Editing the bezel moves only the stack top, and USB headroom resolves to an
// exact raise vs a feasible top-edge notch.
#[test]
fn wave2_sandwich_upper_bezel_is_adjustable_with_unified_elevation() {
    use crate::mechanical::datums::{
        SANDWICH_USB_MIN_ROOF_MM, SandwichUsbResolution, sandwich_resolve_usb,
        sandwich_set_upper_thickness, sandwich_upper_geometry, sandwich_upper_layer_index,
    };
    let layers = crate::test_support::framed_sandwich_layers();
    assert_eq!(layers.len(), 4);
    assert_eq!(layers[3].id, "bezel");
    assert_eq!(layers[3].thickness, 3.0);
    assert_eq!(sandwich_upper_layer_index(&layers), Some(3));
    let mut config = configuration("board");
    config.architecture = EnclosureArchitecture::Sandwich {
        layers: layers.clone(),
    };
    let datums = crate::mechanical::datums::EnclosureDatums::solve(
        crate::mechanical::datums::DatumSolveInput {
            config: &config,
            nominal_floor_z: -config.pcb_thickness,
            occupied_floor_z: -config.pcb_thickness,
            battery_top_z: -config.pcb_thickness,
            battery_height: config.battery_height(),
            wedge_gain_mm: 0.0,
            battery_sloped: false,
        },
    );
    let elevations = crate::mechanical::battery_fit::sandwich_elevations(&layers, &datums);
    let sandwich_top = elevations[elevations.len() - 1];
    let wall_top = crate::mechanical::datums::enclosure_wall_top(&config);
    let enclosure_top = datums.enclosure_top(&config.architecture);
    assert_close(sandwich_top, 8.0);
    assert_close(wall_top, 8.0);
    assert_close(enclosure_top, 8.0);
    assert_close(datums.bottom_z, -4.1);
    // Live height: 3.0 -> 5.0 mm bezel lifts only the stack top to 10.0.
    let upper = sandwich_upper_geometry(&layers, &datums).unwrap();
    assert_close(upper.height_above_plate_mm, 3.0);
    let raised = sandwich_set_upper_thickness(&layers, 5.0).unwrap();
    let raised_elevations = crate::mechanical::battery_fit::sandwich_elevations(&raised, &datums);
    assert_close(raised_elevations[raised_elevations.len() - 1], 10.0);
    assert_eq!(&raised_elevations[..=2], &elevations[..=2]);
    // A 7.5 mm USB corridor top needs a 9.0 mm enclosed top: raise the bezel
    // to 4.0 mm, or keep the lower profile with a top-edge notch.
    assert_eq!(
        sandwich_resolve_usb(&layers, &datums, 0.0, 7.5, SANDWICH_USB_MIN_ROOF_MM),
        Some(SandwichUsbResolution::RaiseTopCase {
            current_top_z: 8.0,
            required_top_z: 9.0,
            raise_delta_mm: 1.0,
            raised_upper_thickness_mm: 4.0,
            notch_feasible: true,
        })
    );
}

// Lane B B1: cable recognition — explicit override wins, bundled MCU USB gets
// the practical default, TRRS/switches/custom-without-cable stay receptacle-only.
#[test]
fn usb_cable_recognition_explicit_mcu_default_and_non_usb_passthrough() {
    let mcu_def = definition(
        "mcu-def",
        "controller",
        Some(("ceoloide/mcu_nice_nano", json!({}))),
    );
    let mcu_part = part_at("mcu", "mcu-def", 36.0, 30.0);
    let mcu_iface = &registry_port_interfaces(&mcu_part, &mcu_def)[0];
    assert_eq!(mcu_iface.cable_access, None);
    let implicit = access::effective_cable_access(mcu_iface, &mcu_def)
        .expect("bundled MCU USB must resolve the default");
    assert_eq!(implicit, CableAccessSpec::usb_c_default());
    assert!(access::is_usb_c_port(mcu_iface, &mcu_def));

    let custom_cable = CableAccessSpec {
        overmold: Some(boardstudio_contracts::CableOvermoldSpec {
            width_mm: 16.0,
            height_mm: 9.0,
        }),
        ..CableAccessSpec::usb_c_default()
    };
    let mut explicit_iface = mcu_iface.clone();
    explicit_iface.cable_access = Some(custom_cable);
    assert_eq!(
        access::effective_cable_access(&explicit_iface, &mcu_def),
        Some(custom_cable)
    );

    for source in [
        "ceoloide/trrs_pj320a",
        "ceoloide/power_switch_smd_side",
        "ceoloide/reset_switch_smd_side",
    ] {
        let def = definition("d", "connector", Some((source, json!({}))));
        let part = part_at("p", "d", 0.0, 0.0);
        for iface in registry_port_interfaces(&part, &def) {
            assert_eq!(
                access::effective_cable_access(&iface, &def),
                None,
                "{source}"
            );
            assert!(!access::is_usb_c_port(&iface, &def), "{source}");
        }
    }
    // Custom definition without explicit cable stays receptacle-only (opt-in).
    let custom = definition("usb-c", "connector", None);
    let custom_part = part_at("jack", "usb-c", 0.0, 0.0);
    let bare = PortInterface {
        id: "usb-c".into(),
        label: "USB-C".into(),
        at: Vec2 { x: 0.0, y: 16.51 },
        out: Vec2 { x: 0.0, y: 1.0 },
        width: 9.0,
        z_bottom: 1.5,
        height: 4.5,
        corner_radius: 1.2,
        max_reach: None,
        cable_access: None,
    };
    assert_eq!(access::effective_cable_access(&bare, &custom), None);
    let mut opted_in = bare.clone();
    opted_in.cable_access = Some(CableAccessSpec::usb_c_default());
    assert!(access::effective_cable_access(&opted_in, &custom).is_some());
    let _ = custom_part;
}

// Custom overmold override (finished envelope, like the default) resizes the
// corridor through actual openings: 16 x 9 centered on the 9 x 4.5 receptacle
// at z 1.5 settles exactly, with no duplicate pad.
#[test]
fn custom_overmold_override_resizes_the_swept_corridor() {
    let mut def = definition("usb-c", "connector", None);
    def.port_interfaces = vec![PortInterface {
        id: "usb-c".into(),
        label: "USB-C".into(),
        at: Vec2 { x: 0.0, y: 16.51 },
        out: Vec2 { x: 0.0, y: 1.0 },
        width: 9.0,
        z_bottom: 1.5,
        height: 4.5,
        corner_radius: 1.2,
        max_reach: None,
        cable_access: Some(CableAccessSpec {
            overmold: Some(boardstudio_contracts::CableOvermoldSpec {
                width_mm: 16.0,
                height_mm: 9.0,
            }),
            ..CableAccessSpec::usb_c_default()
        }),
    }];
    let doc = switch_document(vec![part_at("jack", "usb-c", 36.0, 30.0)], vec![def]);
    let config = configuration("board");
    let wall = vec![rectangle(0.0, 0.0, 73.0, 52.0)];
    let mut floor = -4.1;
    let mut map = KeepoutMap::from_configuration(&config);
    let mut findings = Vec::new();
    let ports = openings(&doc, &config, &wall, &mut floor, &mut map, &mut findings);
    assert!(findings.is_empty(), "{findings:?}");
    assert_eq!(ports.len(), 1);
    assert!(ports[0].cable.is_some());
    // Center 3.75 ± 4.5 => exactly -0.75..8.25; rectangular.
    assert_close(ports[0].opening.z, -0.75);
    assert_close(ports[0].opening.height, 9.0);
    assert_close(ports[0].corner_radius, 0.0);
    let (lo, hi) = points_bounds(&ports[0].opening.points);
    assert_close(hi.x - lo.x, 16.0);
}

// Lane B B1/B3: a wall deeper than `max_recess_mm` blocks with an actionable
// Error (the boot cannot seat) instead of silently clipping the connector.
#[test]
fn usb_recess_beyond_max_blocks_with_an_actionable_error() {
    let def = definition(
        "mcu-def",
        "controller",
        Some(("ceoloide/mcu_nice_nano", json!({}))),
    );
    // Anchor y ~38 (part y 20 + local 18.034); reach to y=52 wall is ~14 mm,
    // beyond the 12.0 mm default max recess but within the 18 mm max reach.
    let doc = switch_document(vec![part_at("mcu", "mcu-def", 36.0, 20.0)], vec![def]);
    let config = configuration("board");
    let wall = vec![rectangle(0.0, 0.0, 73.0, 52.0)];
    let mut floor = -4.1;
    let mut map = KeepoutMap::from_configuration(&config);
    let mut findings = Vec::new();
    let ports = openings(&doc, &config, &wall, &mut floor, &mut map, &mut findings);
    assert!(ports.is_empty(), "blocked recess must cut no opening");
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].id, "mechanical:usb-recess-blocked:mcu");
    assert_eq!(findings[0].severity, Severity::Error);
    assert!(findings[0].message.contains("recess"));
}

// Moving board mounts apply gasket travel exactly once; fixed case mounts
// resolve zero travel so corridors never grow twice.
#[test]
fn moving_mounts_apply_gasket_travel_once_while_fixed_mounts_resolve_zero() {
    let mut config = configuration("board");
    config.architecture = EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Pcb,
        plate_mode: PlateMode::Plated,
        compression: GasketCompressionSpec {
            free_thickness_mm: 2.0,
            preload_ratio: 0.15,
            downward_travel_mm: 0.40,
            upward_travel_mm: 0.25,
            tolerance_mm: 0.10,
            max_compression_ratio: 0.50,
            lateral_clearance_mm: 0.50,
            hard_stop_clearance_mm: 0.40,
        },
        closure: CaseClosureSpec::default_screws(),
        tuning: GasketTuningSpec::default(),
        pad: GasketPadSpec::default(),
        two_piece: None,
    };
    assert_eq!(
        crate::mechanical::datums::port_vertical_travel(&config, false),
        (0.40, 0.25, 0.10)
    );
    assert_eq!(
        crate::mechanical::datums::port_vertical_travel(&config, true),
        (0.0, 0.0, 0.0)
    );
    // Moving MCU USB: finished 0.0..7.5 plus travel once (0.40 down, 0.25
    // up, 0.10 tolerance); the 0.50 fit pad applies to the receptacle only and
    // the overmold still wins, so width stays 13.35.
    let def = definition(
        "mcu-def",
        "controller",
        Some(("ceoloide/mcu_nice_nano", json!({}))),
    );
    let doc = switch_document(vec![part_at("mcu", "mcu-def", 36.0, 30.0)], vec![def]);
    let wall = vec![rectangle(0.0, 0.0, 73.0, 52.0)];
    let mut floor = -4.85;
    let mut map = KeepoutMap::from_configuration(&config);
    let mut findings = Vec::new();
    let ports = openings(&doc, &config, &wall, &mut floor, &mut map, &mut findings);
    assert!(findings.is_empty(), "{findings:?}");
    assert_eq!(ports.len(), 1);
    assert_close(ports[0].opening.z, 0.0 - 0.40 - 0.10);
    assert_close(
        ports[0].opening.z + ports[0].opening.height,
        7.5 + 0.25 + 0.10,
    );
    let (lo, hi) = points_bounds(&ports[0].opening.points);
    assert_close(hi.x - lo.x, 13.35);
}

// Lane B B2: three-layer splits snap each share independently (top snaps to its
// face while lower shares at faces stay exact).
#[test]
fn multibody_split_snaps_each_layer_independently() {
    let mid = walled_body("middle-frame", BodyRole::MidLayer, 2.5, None, 2.0);
    let mut bodies = vec![
        walled_body("bottom", BodyRole::BottomCase, -4.0, Some(4.5), 2.0),
        mid,
        walled_body("top-case", BodyRole::TopCase, 4.5, Some(4.5), 2.0),
    ];
    let mut port = seam_port();
    port.z = 1.5;
    port.height = 9.2;
    let mut findings = Vec::new();
    apply_ports(
        &mut bodies,
        &[auto_port("mcu", port)],
        &[],
        &[],
        &configuration("board"),
        &mut findings,
    );
    assert!(findings.is_empty(), "{findings:?}");
    let spans: Vec<(f64, f64)> = bodies
        .iter()
        .map(|body| {
            let body_cuts = cuts(body);
            let [cut] = body_cuts.as_slice() else {
                panic!("expected one share per layer");
            };
            (cut.1, cut.2)
        })
        .collect();
    assert_eq!(spans, vec![(1.5, 2.5), (2.5, 4.5), (4.5, 11.0)]);
}

// Lane B B2/B3: an insert pocket that cannot contain the corridor plus DFM walls
// stays a solid blank and blocks with an actionable Error.
#[test]
fn undersize_insert_marks_a_blank_and_blocks() {
    for (width, height, label) in [(14.0, 4.0, "short"), (10.2, 4.5, "narrow")] {
        let mut bodies = vec![
            walled_body("bottom", BodyRole::BottomCase, -4.0, Some(5.5), 2.0),
            walled_body("top-case", BodyRole::TopCase, 3.5, Some(5.5), 2.0),
            insert_body(),
        ];
        let tight = PortInsertSpec {
            width,
            height,
            ..insert_spec()
        };
        let mut findings = Vec::new();
        apply_ports(
            &mut bodies,
            &[auto_port("mcu", seam_port())],
            &[],
            &[tight],
            &configuration("board"),
            &mut findings,
        );
        assert_eq!(findings.len(), 1, "{label}");
        assert_eq!(findings[0].id, "mechanical:port-insert-blocked:usb-insert");
        assert_eq!(findings[0].severity, Severity::Error);
        // Housing pockets still cut; the plug stays a blank solid (extrusion
        // only, no through-aperture).
        assert_eq!(cuts(&bodies[0]).len(), 1, "{label}");
        assert_eq!(cuts(&bodies[1]).len(), 1, "{label}");
        assert_eq!(bodies[2].body.ops.len(), 1, "{label} blank has no aperture");
        assert!(
            matches!(bodies[2].body.ops[0], BodyOp::Extrude { .. }),
            "{label} blank stays solid"
        );
    }
}

// USB corridors cut modular side panels; TRRS/switches keep the legacy
// walled-only set.
#[test]
fn usb_cuts_side_panels_while_non_usb_skips_them() {
    fn panel_housing() -> Vec<CaseIR> {
        vec![
            walled_body("bottom", BodyRole::BottomCase, -4.0, Some(5.5), 2.0),
            walled_body("top-case", BodyRole::TopCase, 3.5, Some(5.5), 2.0),
            walled_body("side", BodyRole::SidePanel, 0.0, None, 6.0),
            walled_body("gasket:seam", BodyRole::GasketElement, 1.0, None, 1.0),
            walled_body("gasket:seam:left", BodyRole::GasketElement, 3.0, None, 1.0),
            walled_body("gasket:upper", BodyRole::GasketElement, 3.0, None, 1.0),
            walled_body("gasket:seam:high", BodyRole::GasketElement, 7.0, None, 1.0),
        ]
    }
    // Roomy recess (fitted reach ~14.95 mm) so the side-panel cut proves
    // through without tripping the 12.0 mm default block.
    let usb = AutoPort {
        part_id: "mcu".into(),
        max_reach: MAX_REACH,
        corner_radius: 0.0,
        opening: seam_port(),
        cable: Some(CableAccessSpec {
            max_recess_mm: 20.0,
            ..CableAccessSpec::usb_c_default()
        }),
    };
    let mut bodies = panel_housing();
    let mut findings = Vec::new();
    apply_ports(
        &mut bodies,
        &[usb],
        &[],
        &[],
        &configuration("board"),
        &mut findings,
    );
    assert!(findings.is_empty(), "{findings:?}");
    assert_eq!(cuts(&bodies[0]).len(), 1);
    assert_eq!(cuts(&bodies[1]).len(), 1);
    assert_eq!(cuts(&bodies[2]).len(), 1, "USB must cut the side panel");
    for (index, lo) in [(3, 1.0), (4, 3.0)] {
        let relief = cuts(&bodies[index]);
        assert_eq!(relief.len(), 1);
        assert_eq!((relief[0].1, relief[0].2), (lo, lo + 1.0));
    }
    assert!(cuts(&bodies[5]).is_empty(), "preserve suspension");
    assert!(
        cuts(&bodies[6]).is_empty(),
        "preserve seals above the cable"
    );

    let mut bodies = panel_housing();
    let mut findings = Vec::new();
    apply_ports(
        &mut bodies,
        &[auto_port("jack", seam_port())],
        &[],
        &[],
        &configuration("board"),
        &mut findings,
    );
    assert!(findings.is_empty(), "{findings:?}");
    assert!(cuts(&bodies[2]).is_empty(), "non-USB must skip side panels");
    assert!(bodies[3..].iter().all(|body| cuts(body).is_empty()));
}

// Lane B B3: a USB corridor reaching no wall stock blocks (structural miss);
// non-USB keeps the legacy skip warning.
#[test]
fn usb_missing_wall_blocks_while_non_usb_warns() {
    let bodies = vec![
        walled_body("bottom", BodyRole::BottomCase, -4.0, Some(5.5), 2.0),
        walled_body("top-case", BodyRole::TopCase, 3.5, Some(5.5), 2.0),
    ];
    let short_usb = AutoPort {
        part_id: "mcu".into(),
        max_reach: 0.5,
        corner_radius: 0.0,
        opening: seam_port(),
        cable: Some(CableAccessSpec::usb_c_default()),
    };
    let mut usb_bodies = bodies.clone();
    let mut findings = Vec::new();
    apply_ports(
        &mut usb_bodies,
        &[short_usb],
        &[],
        &[],
        &configuration("board"),
        &mut findings,
    );
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].id, "mechanical:usb-wall-blocked:mcu");
    assert_eq!(findings[0].severity, Severity::Error);

    let short_plain = AutoPort {
        part_id: "jack".into(),
        max_reach: 0.5,
        corner_radius: 0.0,
        opening: seam_port(),
        cable: None,
    };
    let mut plain_bodies = bodies;
    let mut findings = Vec::new();
    apply_ports(
        &mut plain_bodies,
        &[short_plain],
        &[],
        &[],
        &configuration("board"),
        &mut findings,
    );
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].id, "mechanical:auto-port-skipped:jack");
    assert_eq!(findings[0].severity, Severity::Warning);
}

// The independent stock check passes on snapped splits (single and multi) and
// fails on missing cuts and sub-floor films, using each body's own floor.
#[test]
fn verify_corridor_clear_passes_on_snapped_splits_and_fails_on_films() {
    let config = configuration("board");
    let mut bodies = vec![
        walled_body("bottom", BodyRole::BottomCase, -4.0, Some(5.5), 2.0),
        walled_body("top-case", BodyRole::TopCase, 3.5, Some(5.5), 2.0),
    ];
    let port = auto_port("mcu", seam_port());
    assert!(
        access::verify_corridor_clear(&bodies, &port, &config).is_err(),
        "uncut bodies must fail verification"
    );
    let mut findings = Vec::new();
    apply_ports(
        &mut bodies,
        std::slice::from_ref(&port),
        &[],
        &[],
        &config,
        &mut findings,
    );
    assert!(findings.is_empty(), "{findings:?}");
    assert!(
        access::verify_corridor_clear(&bodies, &port, &config).is_ok(),
        "snapped split must verify clear"
    );
    // Single-body production control: one tall shell cut via `apply_ports`
    // verifies clear through the same unified path.
    let mut single = vec![walled_body(
        "bottom",
        BodyRole::BottomCase,
        -4.0,
        Some(13.0),
        2.0,
    )];
    assert!(
        access::verify_corridor_clear(&single, &port, &config).is_err(),
        "uncut single body must fail verification"
    );
    let mut findings = Vec::new();
    apply_ports(
        &mut single,
        std::slice::from_ref(&port),
        &[],
        &[],
        &config,
        &mut findings,
    );
    assert!(findings.is_empty(), "{findings:?}");
    assert!(
        access::verify_corridor_clear(&single, &port, &config).is_ok(),
        "cut single body must verify clear"
    );
    // A cut stopping 0.3 mm short of the top face fails the film guard.
    let mut filmed = vec![walled_body(
        "bottom",
        BodyRole::BottomCase,
        -4.0,
        Some(13.0),
        2.0,
    )];
    let mut short = seam_port();
    short.z = 1.5;
    short.height = 9.2;
    push_port_cut(
        &mut filmed[0].body,
        ExactRing::from_polygon(&short.points),
        1.5,
        10.7,
    );
    let filmed_port = auto_port("mcu", short);
    let err = access::verify_corridor_clear(&filmed, &filmed_port, &config)
        .expect_err("0.3 mm film must fail verification");
    assert!(err.contains("film"), "film message: {err}");
}

// A decoy `PortCutout` at the same Z but elsewhere in XY must not satisfy
// verification; only cuts overlapping the actual corridor count.
#[test]
fn verify_corridor_clear_ignores_decoy_cuts_at_the_same_z() {
    let config = configuration("board");
    let port = auto_port("mcu", seam_port());
    // Decoy far from the corridor (x 50..60 vs corridor x -5..5).
    let mut decoyed = vec![walled_body(
        "bottom",
        BodyRole::BottomCase,
        -4.0,
        Some(13.0),
        2.0,
    )];
    push_port_cut(
        &mut decoyed[0].body,
        ExactRing::from_polygon(&[
            Vec2 { x: 50.0, y: -5.0 },
            Vec2 { x: 50.0, y: 10.05 },
            Vec2 { x: 60.0, y: 10.05 },
            Vec2 { x: 60.0, y: -5.0 },
        ]),
        1.5,
        6.0,
    );
    let err = access::verify_corridor_clear(&decoyed, &port, &config)
        .expect_err("decoy cut must not verify");
    assert!(
        err.contains("overlapping the corridor"),
        "decoy message: {err}"
    );
    // Adding the real corridor cut (same Z, overlapping XY) verifies.
    push_port_cut(
        &mut decoyed[0].body,
        ExactRing::from_polygon(&seam_port().points),
        1.5,
        6.0,
    );
    assert!(
        access::verify_corridor_clear(&decoyed, &port, &config).is_ok(),
        "real cut plus decoy must verify"
    );
}

// Free air is not stock: a port breaching the shell top (open notch) or
// spanning a gap between bodies verifies once each body's own share is cut.
#[test]
fn verify_corridor_clear_allows_open_notches_and_gaps_between_bodies() {
    let config = configuration("board");
    // Open-top notch: port 1.5..12.0 on a single shell spanning -4..11. The
    // share 1.5..11.0 is cut; 11.0..12.0 is air above the shell.
    let mut notched = vec![walled_body(
        "bottom",
        BodyRole::BottomCase,
        -4.0,
        Some(13.0),
        2.0,
    )];
    let mut findings = Vec::new();
    let mut tall = seam_port();
    tall.z = 1.5;
    tall.height = 10.5;
    apply_ports(
        &mut notched,
        &[auto_port("mcu", tall.clone())],
        &[],
        &[],
        &config,
        &mut findings,
    );
    assert!(findings.is_empty(), "{findings:?}");
    assert!(
        access::verify_corridor_clear(&notched, &auto_port("mcu", tall), &config).is_ok(),
        "open-top notch must verify (air above the shell)"
    );
    // Gap between bodies: bottom -4..3.5, top 4.5..11.0 (1.0 mm air at the
    // seam). The port 1.5..6.0 crosses both plus air; both shares cut.
    let mut gapped = vec![
        walled_body("bottom", BodyRole::BottomCase, -4.0, Some(5.5), 2.0),
        walled_body("top-case", BodyRole::TopCase, 4.5, Some(4.5), 2.0),
    ];
    let mut findings = Vec::new();
    apply_ports(
        &mut gapped,
        &[auto_port("mcu", seam_port())],
        &[],
        &[],
        &config,
        &mut findings,
    );
    assert!(findings.is_empty(), "{findings:?}");
    assert!(
        access::verify_corridor_clear(&gapped, &auto_port("mcu", seam_port()), &config).is_ok(),
        "air gap between bodies must verify"
    );
}

// TRRS and side switches keep receptacle-only geometry (no cable sweep).
#[test]
fn trrs_and_switches_keep_receptacle_geometry() {
    for (source, params, at, width, bottom, height) in [
        (
            "ceoloide/trrs_pj320a",
            json!({}),
            (36.0, 40.0),
            6.5,
            0.0,
            6.5,
        ),
        (
            "ceoloide/power_switch_smd_side",
            json!({}),
            (60.0, 30.0),
            7.0,
            0.0,
            2.5,
        ),
        (
            "ceoloide/reset_switch_smd_side",
            json!({}),
            (36.0, 40.0),
            4.0,
            0.0,
            2.2,
        ),
    ] {
        let def = definition("d", "connector", Some((source, params)));
        let part = part_at("p", "d", at.0, at.1);
        let doc = switch_document(vec![part], vec![def]);
        let config = configuration("board");
        let wall = vec![rectangle(0.0, 0.0, 73.0, 52.0)];
        let mut floor = -4.1;
        let mut map = KeepoutMap::from_configuration(&config);
        let mut findings = Vec::new();
        let ports = openings(&doc, &config, &wall, &mut floor, &mut map, &mut findings);
        assert!(findings.is_empty(), "{source}: {findings:?}");
        assert_eq!(ports.len(), 1, "{source}");
        assert_eq!(ports[0].cable, None, "{source} must not sweep cable");
        assert_close(ports[0].opening.z, bottom - config.clearance);
        assert_close(ports[0].opening.height, height + 2.0 * config.clearance);
        // Corridor width is the narrow plan dimension (lateral to `out`).
        let (lo, hi) = points_bounds(&ports[0].opening.points);
        let narrow = (hi.x - lo.x).min(hi.y - lo.y);
        assert_close(narrow, width + 2.0 * config.clearance);
    }
}

// USB cable cuts stay rectangular even with a nonzero corner radius (rounding
// would pinch the plug entry); non-USB keeps its rounded aperture.
#[test]
fn usb_cuts_stay_rectangular_while_non_usb_keeps_rounding() {
    fn housing() -> Vec<CaseIR> {
        vec![walled_body(
            "bottom",
            BodyRole::BottomCase,
            -4.0,
            Some(13.0),
            2.0,
        )]
    }
    let config = configuration("board");
    let has_arc = |ring: &ExactRing| {
        ring.segments
            .iter()
            .any(|seg| matches!(seg, RingSegment::Arc { .. }))
    };
    // USB with a 1.5 mm radius still cuts a line-only rectangle. Roomy
    // recess so the ~14.95 mm fitted reach does not block the shape proof.
    let usb = AutoPort {
        part_id: "mcu".into(),
        max_reach: MAX_REACH,
        corner_radius: 1.5,
        opening: seam_port(),
        cable: Some(CableAccessSpec {
            max_recess_mm: 20.0,
            ..CableAccessSpec::usb_c_default()
        }),
    };
    let mut bodies = housing();
    let mut findings = Vec::new();
    apply_ports(&mut bodies, &[usb], &[], &[], &config, &mut findings);
    assert!(findings.is_empty(), "{findings:?}");
    let usb_cuts = cuts(&bodies[0]);
    assert_eq!(usb_cuts.len(), 1);
    assert!(!has_arc(usb_cuts[0].0), "USB cut must be rectangular");
    // Non-USB with the same radius keeps its arcs.
    let plain = AutoPort {
        part_id: "jack".into(),
        max_reach: MAX_REACH,
        corner_radius: 1.5,
        opening: seam_port(),
        cable: None,
    };
    let mut bodies = housing();
    let mut findings = Vec::new();
    apply_ports(&mut bodies, &[plain], &[], &[], &config, &mut findings);
    assert!(findings.is_empty(), "{findings:?}");
    let plain_cuts = cuts(&bodies[0]);
    assert_eq!(plain_cuts.len(), 1);
    assert!(has_arc(plain_cuts[0].0), "non-USB keeps rounding");
}

// Single-body ports settle inserts through the same unified path as splits:
// the housing widens to the pocket and the plug cuts its through-aperture.
#[test]
fn single_body_ports_settle_inserts_like_splits() {
    let config = configuration("board");
    let mut bodies = vec![
        walled_body("bottom", BodyRole::BottomCase, -4.0, Some(13.0), 2.0),
        insert_body(),
    ];
    let mut findings = Vec::new();
    apply_ports(
        &mut bodies,
        &[auto_port("mcu", seam_port())],
        &[],
        &[insert_spec()],
        &config,
        &mut findings,
    );
    assert!(findings.is_empty(), "{findings:?}");
    // Housing pocket widened to the 14 mm insert (corridor is 10 mm).
    let housing = cuts(&bodies[0]);
    assert_eq!(housing.len(), 1);
    let points = ring_points(housing[0].0);
    let xs: Vec<f64> = points.iter().map(|p| p.x).collect();
    assert_close(xs.iter().cloned().fold(f64::INFINITY, f64::min), -7.0);
    assert_close(xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max), 7.0);
    // Plug settled with its through-aperture (extrusion + slot).
    assert_eq!(bodies[1].body.ops.len(), 2);
    assert!(matches!(bodies[1].body.ops[0], BodyOp::Extrude { .. }));
    assert!(matches!(
        bodies[1].body.ops[1],
        BodyOp::SubtractPrism {
            semantic: Some(FeatureSemantic::PortCutout),
            ..
        }
    ));
}

// USB inserts need side cheeks plus top/bottom bridges to stay connected: a
// 13.35 x 7.5 corridor in a 14 x 7.5 plug blocks (no bridges), while a
// 14 x 9 plug cuts a corridor-height aperture retaining both bridges.
#[test]
fn usb_insert_aperture_needs_bridges_to_stay_connected() {
    fn usb_port() -> AutoPort {
        // 13.35 wide corridor (x -6.675..6.675) spanning z 0..7.5. Roomy
        // recess so the insert fit (not the wall depth) is under test.
        let mut opening = seam_port();
        opening.points = vec![
            Vec2 { x: -6.675, y: -5.0 },
            Vec2 {
                x: -6.675,
                y: 10.05,
            },
            Vec2 { x: 6.675, y: 10.05 },
            Vec2 { x: 6.675, y: -5.0 },
        ];
        opening.z = 0.0;
        opening.height = 7.5;
        AutoPort {
            part_id: "mcu".into(),
            max_reach: MAX_REACH,
            corner_radius: 0.0,
            opening,
            cable: Some(CableAccessSpec {
                max_recess_mm: 20.0,
                ..CableAccessSpec::usb_c_default()
            }),
        }
    }
    fn housing() -> Vec<CaseIR> {
        vec![
            walled_body("bottom", BodyRole::BottomCase, -4.0, Some(5.5), 2.0),
            walled_body("top-case", BodyRole::TopCase, 3.5, Some(5.5), 2.0),
            insert_body(),
        ]
    }
    let config = configuration("board");
    // Flush-height plug: no room for bridges, so it stays a blank and blocks.
    let flush = PortInsertSpec {
        width: 14.0,
        height: 7.5,
        ..insert_spec()
    };
    let mut bodies = housing();
    let mut findings = Vec::new();
    apply_ports(
        &mut bodies,
        &[usb_port()],
        &[],
        &[flush],
        &config,
        &mut findings,
    );
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].id, "mechanical:port-insert-blocked:usb-insert");
    assert_eq!(findings[0].severity, Severity::Error);
    assert_eq!(bodies[2].body.ops.len(), 1, "blank stays solid");
    // Tall plug: aperture spans the 7.5 corridor inside the 9.0 plug, leaving
    // 0.75 mm bridges top and bottom.
    let tall = PortInsertSpec {
        width: 14.0,
        height: 9.0,
        ..insert_spec()
    };
    let mut bodies = housing();
    let mut findings = Vec::new();
    apply_ports(
        &mut bodies,
        &[usb_port()],
        &[],
        &[tall],
        &config,
        &mut findings,
    );
    assert!(findings.is_empty(), "{findings:?}");
    let slot = &bodies[2];
    assert_eq!(slot.body.thickness, 9.0);
    let aperture = slot
        .body
        .ops
        .iter()
        .find_map(|op| match op {
            BodyOp::SubtractPrism {
                z_min,
                z_max,
                semantic: Some(FeatureSemantic::PortCutout),
                ..
            } => Some((*z_min, *z_max)),
            _ => None,
        })
        .expect("tall USB plug cuts its aperture");
    assert_close(aperture.0, 0.0);
    assert_close(aperture.1, 7.5);
}

// A finished wall deeper than `max_recess_mm` blocks at Stage 2 even when the
// pre-placement frame wall passed: the boot cannot seat through deep shells.
#[test]
fn fitted_wall_beyond_max_recess_blocks_at_stage_two() {
    // seam_port anchors at y -4.95; body walls at y 10 give ~14.95 mm fitted
    // reach, beyond the 12.0 default but within the 18 mm max reach.
    let usb = AutoPort {
        part_id: "mcu".into(),
        max_reach: MAX_REACH,
        corner_radius: 0.0,
        opening: seam_port(),
        cable: Some(CableAccessSpec::usb_c_default()),
    };
    let mut bodies = vec![
        walled_body("bottom", BodyRole::BottomCase, -4.0, Some(5.5), 2.0),
        walled_body("top-case", BodyRole::TopCase, 3.5, Some(5.5), 2.0),
    ];
    let mut findings = Vec::new();
    apply_ports(
        &mut bodies,
        &[usb],
        &[],
        &[],
        &configuration("board"),
        &mut findings,
    );
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].id, "mechanical:usb-recess-blocked:mcu");
    assert_eq!(findings[0].severity, Severity::Error);
    assert!(bodies.iter().all(|body| cuts(body).is_empty()));
    // Control: a generous recess limit (20 mm) cuts both shares.
    let roomy = AutoPort {
        part_id: "mcu".into(),
        max_reach: MAX_REACH,
        corner_radius: 0.0,
        opening: seam_port(),
        cable: Some(CableAccessSpec {
            max_recess_mm: 20.0,
            ..CableAccessSpec::usb_c_default()
        }),
    };
    let mut bodies = vec![
        walled_body("bottom", BodyRole::BottomCase, -4.0, Some(5.5), 2.0),
        walled_body("top-case", BodyRole::TopCase, 3.5, Some(5.5), 2.0),
    ];
    let mut findings = Vec::new();
    apply_ports(
        &mut bodies,
        &[roomy],
        &[],
        &[],
        &configuration("board"),
        &mut findings,
    );
    assert!(findings.is_empty(), "{findings:?}");
    assert_eq!(cuts(&bodies[0]).len(), 1);
    assert_eq!(cuts(&bodies[1]).len(), 1);
}

// A switch volume crossing the USB corridor blocks with an Error; the same
// obstruction on a TRRS port keeps the legacy skip warning.
#[test]
fn usb_obstruction_blocks_while_trrs_warns() {
    let wall = vec![rectangle(0.0, 0.0, 73.0, 52.0)];
    // USB control via production `openings`: MCU plus a switch body dropped
    // directly onto the corridor centerline.
    let mcu_def = definition(
        "mcu-def",
        "controller",
        Some(("ceoloide/mcu_nice_nano", json!({}))),
    );
    let mcu = part_at("mcu", "mcu-def", 36.0, 30.0);
    let doc = switch_document(vec![mcu], vec![mcu_def]);
    let config = configuration("board");
    let mut floor = -4.1;
    let mut map = KeepoutMap::from_configuration(&config);
    map.add_with_z(
        "switch",
        KeepoutKind::SwitchHousing,
        vec![
            Vec2 { x: 30.0, y: 44.0 },
            Vec2 { x: 42.0, y: 44.0 },
            Vec2 { x: 42.0, y: 50.0 },
            Vec2 { x: 30.0, y: 50.0 },
        ],
        (0.0, 7.5),
    );
    let mut findings = Vec::new();
    let ports = openings(&doc, &config, &wall, &mut floor, &mut map, &mut findings);
    assert!(ports.is_empty(), "obstructed USB cuts no opening");
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].id, "mechanical:usb-obstructed:mcu");
    assert_eq!(findings[0].severity, Severity::Error);
    // TRRS control: same obstruction shape on its own corridor warns only.
    let trrs_def = definition(
        "trrs-def",
        "connector",
        Some(("ceoloide/trrs_pj320a", json!({}))),
    );
    let trrs = part_at("jack", "trrs-def", 36.0, 40.0);
    let trrs_doc = switch_document(vec![trrs], vec![trrs_def]);
    let mut floor = -4.1;
    let mut map = KeepoutMap::from_configuration(&config);
    map.add_with_z(
        "switch",
        KeepoutKind::SwitchHousing,
        vec![
            Vec2 { x: 30.0, y: 44.0 },
            Vec2 { x: 42.0, y: 44.0 },
            Vec2 { x: 42.0, y: 50.0 },
            Vec2 { x: 30.0, y: 50.0 },
        ],
        (0.0, 6.5),
    );
    let mut findings = Vec::new();
    let ports = openings(
        &trrs_doc,
        &config,
        &wall,
        &mut floor,
        &mut map,
        &mut findings,
    );
    assert!(ports.is_empty(), "obstructed TRRS cuts no opening");
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].id, "mechanical:auto-port-skipped:jack");
    assert_eq!(findings[0].severity, Severity::Warning);
}

// Pinned before Batch 3 item 8 extraction: nonzero origin + 37-degree rotation
// must stay bit-exact when board aperture preparation and the oriented
// rectangle move into shared helpers. Poses persist and hash, so even a 1-ULP
// reassociation drift breaks saved geometry (see `part_to_world_bit_order`).
#[test]
fn board_aperture_37deg_nonzero_origin_is_bit_exact() {
    use crate::test_support::part_full;
    let mut mcu_def = definition(
        "mcu-def",
        "controller",
        Some(("ceoloide/mcu_nice_nano", json!({}))),
    );
    // Declared interface wins over the registry; bundled MCU id keeps the USB
    // default cable so the sweep covers the overmold.
    mcu_def.port_interfaces = vec![PortInterface {
        id: "usb-c".into(),
        label: "USB-C".into(),
        at: Vec2 { x: 1.1, y: -2.25 },
        out: Vec2 { x: 0.0, y: 1.0 },
        width: 9.0,
        z_bottom: 1.5,
        height: 4.5,
        corner_radius: 1.2,
        max_reach: Some(40.0),
        cable_access: None,
    }];
    let part = part_full("mcu", "mcu-def", "mcu", 30.25, 47.6, 37.0, Side::Front);
    let doc = switch_document(vec![part], vec![mcu_def]);
    let config = configuration("board");
    let wall = vec![rectangle(0.0, 0.0, 73.0, 52.0)];
    let mut floor = -4.1;
    let mut map = KeepoutMap::from_configuration(&config);
    let mut findings = Vec::new();
    let ports = openings(&doc, &config, &wall, &mut floor, &mut map, &mut findings);
    assert!(findings.is_empty(), "{findings:?}");
    let [port] = ports.as_slice() else {
        panic!("expected one 37-degree USB opening, got {}", ports.len());
    };
    assert!(port.cable.is_some(), "bundled USB must sweep cable");
    // Exact bits captured from the pre-extraction implementation; the shared
    // helpers must reproduce them verbatim.
    let points = &port.opening.points;
    assert_eq!(points.len(), 4);
    assert_eq!(points[0].x.to_bits(), 0x4042ebf9f582384d);
    assert_eq!(points[0].y.to_bits(), 0x4049389ba6fe93e2);
    assert_eq!(points[1].x.to_bits(), 0x403e95dcb8b654a8);
    assert_eq!(points[1].y.to_bits(), 0x404e097e26c0d016);
    assert_eq!(points[2].x.to_bits(), 0x4033ec720a9b58dc);
    assert_eq!(points[2].y.to_bits(), 0x404a051c7c02ed4c);
    assert_eq!(points[3].x.to_bits(), 0x403b2e893ce974ce);
    assert_eq!(points[3].y.to_bits(), 0x40453439fc40b118);
    assert_eq!(port.opening.z.to_bits(), 0x0);
    assert_eq!(port.opening.height.to_bits(), 0x401e000000000000);
}
