use super::*;
use crate::geometry2d::inside_outline;
use crate::test_support::{
    assert_close, configuration, definition, part_at, rectangle, switch_document,
};
use serde_json::json;

fn clips(body: &CaseIR) -> &Vec<CaseOpening> {
    body.body.openings.as_ref().unwrap()
}

fn walled_body(
    id: &str,
    role: BodyRole,
    z: f64,
    wall_height: Option<f64>,
    thickness: f64,
) -> CaseIR {
    CaseIR {
        revision: 7,
        body: CaseBody {
            id: id.into(),
            name: id.into(),
            role: Some(role),
            z: Some(z),
            wall_height,
            thickness,
            clearance: 0.0,
            kind: CaseKind::Tray,
            board_id: "board".into(),
            ..CaseBody::default()
        },
        contours: vec![rectangle(-10.0, -10.0, 10.0, 10.0)],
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
    slot.body.kind = CaseKind::Plate;
    slot.body.z = None;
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
            let bottom = if back {
                -(config.pcb_thickness + standoff + interface.z_bottom + interface.height)
            } else {
                standoff + interface.z_bottom
            };
            assert_close(port.opening.z, bottom - config.clearance);
            assert_close(
                port.opening.height,
                interface.height + 2.0 * config.clearance,
            );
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
    let mut diagnostics = Vec::new();
    split_port_across_bodies(&mut bodies, &seam_port(), MAX_REACH, None, &mut diagnostics);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let bottom = clips(&bodies[0]);
    assert_eq!(bottom.len(), 1);
    assert_eq!(bottom[0].z, 1.5);
    assert_eq!(bottom[0].height, 2.0);
    assert_eq!(bottom[0].points, seam_port().points);
    let top = clips(&bodies[1]);
    assert_eq!(top.len(), 1);
    assert_eq!(top[0].z, 3.5);
    assert_eq!(top[0].height, 2.5);
    for body in &bodies[..2] {
        assert_eq!(
            body.body.feature_semantics.get("opening:0"),
            Some(&FeatureSemantic::PortCutout)
        );
    }
    assert!(bodies[2].body.openings.is_none());
}

#[test]
fn seam_ports_split_across_three_stacked_layers() {
    // bottom: [-4, 2.5] (z=-4, t=2, wall=4.5); mid: [2.5, 4.5] (Plate); top: [4.5, 11.0]
    let mut mid = walled_body("middle-frame", BodyRole::MidLayer, 2.5, None, 2.0);
    mid.body.kind = CaseKind::Plate;
    let mut bodies = vec![
        walled_body("bottom", BodyRole::BottomCase, -4.0, Some(4.5), 2.0),
        mid,
        walled_body("top-case", BodyRole::TopCase, 4.5, Some(4.5), 2.0),
    ];
    split_port_across_bodies(&mut bodies, &seam_port(), MAX_REACH, None, &mut Vec::new());
    let spans: Vec<(f64, f64)> = bodies
        .iter()
        .map(|body| {
            let [opening] = clips(body).as_slice() else {
                panic!("expected one clipped opening per layer");
            };
            (opening.z, opening.height)
        })
        .collect();
    assert_eq!(spans, vec![(1.5, 1.0), (2.5, 2.0), (4.5, 1.5)]);
    for body in &bodies {
        assert_eq!(
            body.body.feature_semantics.get("opening:0"),
            Some(&FeatureSemantic::PortCutout)
        );
    }
}

#[test]
fn single_body_ports_keep_the_existing_opening() {
    let mut bodies = vec![walled_body(
        "bottom",
        BodyRole::BottomCase,
        -4.0,
        Some(15.0),
        2.0,
    )];
    split_port_across_bodies(&mut bodies, &seam_port(), MAX_REACH, None, &mut Vec::new());
    assert!(bodies[0].body.openings.is_none());
}

#[test]
fn pre_populated_bottom_port_still_splits_and_clips_across_two_piece_bodies() {
    let mut bodies = vec![
        walled_body("bottom", BodyRole::BottomCase, -4.0, Some(5.5), 2.0),
        walled_body("top-case", BodyRole::TopCase, 3.5, Some(5.5), 2.0),
    ];
    // Simulates build_base_enclosure pre-populating bottom with the unclipped port.
    bodies[0].body.openings = Some(vec![seam_port()]);
    let mut diagnostics = Vec::new();
    split_port_across_bodies(&mut bodies, &seam_port(), MAX_REACH, None, &mut diagnostics);
    assert!(diagnostics.is_empty());
    assert_eq!(clips(&bodies[0]).len(), 1);
    assert_eq!(clips(&bodies[0])[0].z, 1.5);
    assert_eq!(clips(&bodies[0])[0].height, 2.0);
    assert_eq!(clips(&bodies[1]).len(), 1);
    assert_eq!(clips(&bodies[1])[0].z, 3.5);
    assert_eq!(clips(&bodies[1])[0].height, 2.5);
    for body in &bodies {
        assert_eq!(
            body.body.feature_semantics.get("opening:0"),
            Some(&FeatureSemantic::PortCutout)
        );
    }
}

#[test]
fn degenerate_ports_do_not_split() {
    let mut bodies = vec![
        walled_body("bottom", BodyRole::BottomCase, -4.0, Some(5.5), 2.0),
        walled_body("top-case", BodyRole::TopCase, 3.5, Some(5.5), 2.0),
    ];
    let mut triangle = seam_port();
    triangle.points.pop();
    split_port_across_bodies(&mut bodies, &triangle, MAX_REACH, None, &mut Vec::new());
    assert!(bodies.iter().all(|body| body.body.openings.is_none()));
}

#[test]
fn inserts_widen_the_pocket_and_settle_the_insert_body() {
    let mut bodies = vec![
        walled_body("bottom", BodyRole::BottomCase, -4.0, Some(5.5), 2.0),
        walled_body("top-case", BodyRole::TopCase, 3.5, Some(5.5), 2.0),
        insert_body(),
    ];
    let mut diagnostics = Vec::new();
    split_port_across_bodies(
        &mut bodies,
        &seam_port(),
        MAX_REACH,
        Some(&insert_spec()),
        &mut diagnostics,
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    for body in &bodies[..2] {
        let [opening] = clips(body).as_slice() else {
            panic!("expected one pocket per body");
        };
        let xs: Vec<f64> = opening.points.iter().map(|point| point.x).collect();
        assert_close(xs.iter().cloned().fold(f64::INFINITY, f64::min), -7.0);
        assert_close(xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max), 7.0);
    }
    // The Z spans stay the exact body overlaps; the plug crosses the seam.
    assert_eq!(clips(&bodies[0])[0].height, 2.0);
    assert_eq!(clips(&bodies[1])[0].height, 2.5);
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
    let mut diagnostics = Vec::new();
    split_port_across_bodies(
        &mut bodies,
        &seam_port(),
        MAX_REACH,
        Some(&tall),
        &mut diagnostics,
    );
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(
        diagnostics[0].id,
        "mechanical:port-insert-misfit:usb-insert"
    );
    assert_eq!(diagnostics[0].severity, Severity::Warning);
    assert_eq!(clips(&bodies[0]).len(), 1);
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
    let mut diagnostics = Vec::new();
    split_port_across_bodies(
        &mut bodies,
        &seam_port(),
        MAX_REACH,
        Some(&broken),
        &mut diagnostics,
    );
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(
        diagnostics[0].id,
        "mechanical:port-insert-invalid:usb-insert"
    );
    assert_eq!(clips(&bodies[0])[0].points, seam_port().points);
    assert!(bodies[2].contours.is_empty());
}

#[test]
fn missing_insert_bodies_warn() {
    let mut bodies = vec![
        walled_body("bottom", BodyRole::BottomCase, -4.0, Some(5.5), 2.0),
        walled_body("top-case", BodyRole::TopCase, 3.5, Some(5.5), 2.0),
    ];
    let mut diagnostics = Vec::new();
    split_port_across_bodies(
        &mut bodies,
        &seam_port(),
        MAX_REACH,
        Some(&insert_spec()),
        &mut diagnostics,
    );
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(
        diagnostics[0].id,
        "mechanical:port-insert-missing:usb-insert"
    );
    // The housing pockets are still widened without the solid.
    let xs: Vec<f64> = clips(&bodies[0])[0]
        .points
        .iter()
        .map(|point| point.x)
        .collect();
    assert_close(xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max), 7.0);
}

#[test]
fn fit_openings_splits_undistributed_multi_body_ports() {
    let mut bodies = vec![
        walled_body("bottom", BodyRole::BottomCase, -4.0, Some(5.5), 2.0),
        walled_body("top-case", BodyRole::TopCase, 3.5, Some(5.5), 2.0),
    ];
    let automatic = vec![AutoPort {
        part_id: "mcu".into(),
        max_reach: MAX_REACH,
        corner_radius: 0.0,
        opening: seam_port(),
    }];
    let mut findings = Vec::new();
    apply_ports(
        &mut bodies,
        &automatic,
        &[],
        &[],
        false,
        &configuration("board"),
        &mut findings,
    );
    assert!(findings.is_empty(), "{findings:?}");
    assert_eq!(clips(&bodies[0])[0].z, 1.5);
    assert_eq!(clips(&bodies[0])[0].height, 2.0);
    assert_eq!(clips(&bodies[1])[0].z, 3.5);
    assert_eq!(clips(&bodies[1])[0].height, 2.5);
}

#[test]
fn fit_openings_keeps_predistributed_clones_unsplit() {
    let mut bodies = vec![
        walled_body("bottom", BodyRole::BottomCase, -4.0, Some(5.5), 2.0),
        walled_body("top-case", BodyRole::TopCase, 3.5, Some(5.5), 2.0),
    ];
    for body in &mut bodies {
        body.body.openings = Some(vec![seam_port()]);
    }
    let automatic = vec![AutoPort {
        part_id: "mcu".into(),
        max_reach: MAX_REACH,
        corner_radius: 0.0,
        opening: seam_port(),
    }];
    let mut findings = Vec::new();
    apply_ports(
        &mut bodies,
        &automatic,
        &[],
        &[],
        true,
        &configuration("board"),
        &mut findings,
    );
    assert!(findings.is_empty(), "{findings:?}");
    for body in &bodies {
        assert_eq!(body.body.openings.as_ref().unwrap().len(), 1);
    }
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

fn distributed_top_port(z: f64, height: f64) -> (Vec<CaseIR>, Vec<AutoPort>) {
    let mut bodies = vec![
        walled_body("bottom", BodyRole::BottomCase, -4.0, Some(5.5), 2.0),
        walled_body("top-case", BodyRole::TopCase, 3.5, Some(5.5), 2.0),
    ];
    let opening = top_body_port(z, height);
    bodies[1].body.openings = Some(vec![opening.clone()]);
    bodies[1]
        .body
        .feature_semantics
        .insert("opening:0".into(), FeatureSemantic::PortCutout);
    let automatic = vec![AutoPort {
        part_id: "mcu".into(),
        max_reach: MAX_REACH,
        corner_radius: 0.0,
        opening,
    }];
    (bodies, automatic)
}

#[test]
fn fit_openings_merges_a_single_body_port_a_film_above_the_seam_into_the_seam() {
    // Port bottom 0.1 mm above the top body's base (the parting seam) would
    // leave an unprintable 0.1 mm floor; the cut extends to the seam instead.
    let (mut bodies, automatic) = distributed_top_port(3.6, 4.0);
    let mut findings = Vec::new();
    apply_ports(
        &mut bodies,
        &automatic,
        &[],
        &[],
        false,
        &configuration("board"),
        &mut findings,
    );
    assert!(findings.is_empty(), "{findings:?}");
    assert_close(clips(&bodies[1])[0].z, 3.5);
    assert_close(clips(&bodies[1])[0].height, 4.1);
}

#[test]
fn fit_openings_merges_a_single_body_port_a_film_below_the_top_face_into_it() {
    // Top body spans 3.5..11.0; a port ending 0.1 mm below its top merges up.
    let (mut bodies, automatic) = distributed_top_port(6.9, 4.0);
    let mut findings = Vec::new();
    apply_ports(
        &mut bodies,
        &automatic,
        &[],
        &[],
        false,
        &configuration("board"),
        &mut findings,
    );
    assert!(findings.is_empty(), "{findings:?}");
    assert_close(clips(&bodies[1])[0].z, 6.9);
    assert_close(clips(&bodies[1])[0].height, 4.1);
}

#[test]
fn fit_openings_keeps_a_single_body_port_with_a_printable_floor() {
    // A 1.0 mm floor above the seam is printable stock, not a film.
    let (mut bodies, automatic) = distributed_top_port(4.5, 4.0);
    let mut findings = Vec::new();
    apply_ports(
        &mut bodies,
        &automatic,
        &[],
        &[],
        false,
        &configuration("board"),
        &mut findings,
    );
    assert!(findings.is_empty(), "{findings:?}");
    assert_close(clips(&bodies[1])[0].z, 4.5);
    assert_close(clips(&bodies[1])[0].height, 4.0);
}

#[test]
fn fit_openings_snap_leaves_another_port_at_the_same_height_alone() {
    // A second port cut at the same z span elsewhere in the body is not this
    // port's cut and must keep its own floor.
    let (mut bodies, automatic) = distributed_top_port(3.6, 4.0);
    let mut other = top_body_port(3.6, 4.0);
    for point in &mut other.points {
        point.x += 30.0;
    }
    bodies[1].body.openings.as_mut().unwrap().push(other);
    bodies[1]
        .body
        .feature_semantics
        .insert("opening:1".into(), FeatureSemantic::PortCutout);
    let mut findings = Vec::new();
    apply_ports(
        &mut bodies,
        &automatic,
        &[],
        &[],
        false,
        &configuration("board"),
        &mut findings,
    );
    assert_close(clips(&bodies[1])[0].z, 3.5);
    assert_close(clips(&bodies[1])[1].z, 3.6);
    assert_close(clips(&bodies[1])[1].height, 4.0);
}

#[test]
fn attachment_port_a_film_above_the_seam_merges_into_the_seam() {
    // Attachment ports (daughterboard USB-C corridors) take the same snap as
    // automatic ports instead of leaving a 0.1 mm floor above the seam.
    let mut bodies = vec![
        walled_body("bottom", BodyRole::BottomCase, -4.0, Some(5.5), 2.0),
        walled_body("top-case", BodyRole::TopCase, 3.5, Some(5.5), 2.0),
    ];
    let extra = vec![AutoPort {
        part_id: "daughterboard-usb".into(),
        max_reach: MAX_REACH,
        corner_radius: 0.0,
        opening: top_body_port(3.6, 4.0),
    }];
    let mut findings = Vec::new();
    apply_ports(
        &mut bodies,
        &[],
        &extra,
        &[],
        false,
        &configuration("board"),
        &mut findings,
    );
    assert!(findings.is_empty(), "{findings:?}");
    let cut = clips(&bodies[1]).last().unwrap();
    assert_close(cut.z, 3.5);
    assert_close(cut.height, 4.1);
}

#[test]
fn invalid_declared_port_interfaces_are_skipped_and_out_is_normalized() {
    let mut bad_def = definition("bad-usb", "connector", None);
    bad_def.port_interfaces = vec![
        PortInterface {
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
    let doc = switch_document(vec![part_at("jack", "bad-usb", 36.0, 30.0)], vec![bad_def]);
    let config = configuration("board");
    let wall = vec![rectangle(0.0, 0.0, 73.0, 52.0)];
    let mut floor = -4.1;
    let mut map = KeepoutMap::from_configuration(&config);
    let mut findings = Vec::new();
    let ports = openings(&doc, &config, &wall, &mut floor, &mut map, &mut findings);
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].id, "mechanical:auto-port-skipped:jack");
    assert_eq!(ports.len(), 1);
    // Width must not be doubled by non-unit `out=(0, 2)`.
    let (lo, hi) = points_bounds(&ports[0].opening.points);
    assert_close(hi.x - lo.x, 9.0 + 2.0 * config.clearance.max(0.2));
}

#[test]
fn gasket_board_usb_port_sweeps_vertically_preserves_corner_radius_and_allows_upper_wall_ports() {
    let mut usb_def = definition("usb", "connector", None);
    usb_def.port_interfaces = vec![PortInterface {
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
