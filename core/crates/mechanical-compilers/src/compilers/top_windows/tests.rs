use super::*;
use crate::geometry2d::points_bounds;
use crate::mechanical::resolve;
use crate::test_support::{
    assert_prepares, body, body_by_role, body_in, catalogue_definition, configuration, definition,
    framed_sandwich_layers, part_at, part_full, rect_points, rectangle, rectangle_gasket_fixture,
    switch_document, two_piece_spec,
};

const DISPLAY_X: f64 = 50.0;
const DISPLAY_Y: f64 = 35.0;

fn display_document(source: &str) -> (ProjectDoc, PartDefinition) {
    let definition = catalogue_definition(source);
    assert!(
        !definition.top_interfaces.is_empty(),
        "catalogue {source} must carry top_interfaces"
    );
    let part = part_at("display", &definition.id, DISPLAY_X, DISPLAY_Y);
    let mut document = switch_document(vec![part], vec![definition.clone()]);
    document.mechanical_auto = true;
    (document, definition)
}

struct Cut {
    semantic: FeatureSemantic,
    min: Vec2,
    max: Vec2,
    z: f64,
    height: f64,
}

fn ring_points(ring: &ExactRing) -> Vec<Vec2> {
    let mut points = vec![ring.start];
    for segment in &ring.segments {
        points.push(match *segment {
            RingSegment::Line { end } | RingSegment::Arc { end, .. } => end,
        });
    }
    points
}

/// Tagged cuts on a body from its lowered [`BodyOp::SubtractPrism`] ops.
fn cuts(body: &CaseIR) -> Vec<Cut> {
    let mut out = Vec::new();
    for op in &body.body.ops {
        if let BodyOp::SubtractPrism {
            ring,
            z_min,
            z_max,
            semantic: Some(semantic),
            ..
        } = op
        {
            let (min, max) = points_bounds(&ring_points(ring));
            out.push(Cut {
                semantic: *semantic,
                min,
                max,
                z: *z_min,
                height: z_max - z_min,
            });
        }
    }
    out
}

fn close(actual: f64, expected: f64) -> bool {
    (actual - expected).abs() < 0.01
}

#[track_caller]
fn assert_has_cut(
    body: &CaseIR,
    semantic: FeatureSemantic,
    min: (f64, f64),
    max: (f64, f64),
    z: f64,
    height: f64,
) {
    let found = cuts(body).iter().any(|cut| {
        cut.semantic == semantic
            && close(cut.min.x, min.0)
            && close(cut.min.y, min.1)
            && close(cut.max.x, max.0)
            && close(cut.max.y, max.1)
            && close(cut.z, z)
            && close(cut.height, height)
    });
    assert!(
        found,
        "body '{}' is missing {semantic:?} cut [{min:?}..{max:?}] z={z}+{height}; got {:?}",
        body.body.id,
        cuts(body)
            .iter()
            .map(|cut| (
                cut.semantic,
                (cut.min.x, cut.min.y),
                (cut.max.x, cut.max.y),
                cut.z,
                cut.height
            ))
            .collect::<Vec<_>>(),
    );
}

#[test]
fn displays_cut_plate_window_and_recess_on_gasket_top_mount_and_sandwich() {
    let outline = vec![rectangle(0.0, 0.0, 100.0, 70.0)];
    let (base_gasket_doc, gasket_contours) = rectangle_gasket_fixture();
    for source in ["ceoloide/display_nice_view", "ceoloide/display_ssd1306"] {
        let (base_doc, definition) = display_document(source);

        // 2-piece Gasket resolves from the rectangle fixture's gasket architecture.
        let mut gasket_doc = base_gasket_doc.clone();
        gasket_doc.definitions.push(definition.clone());
        gasket_doc
            .parts
            .push(part_at("display", &definition.id, DISPLAY_X, DISPLAY_Y));
        gasket_doc.boards[0].part_ids.push("display".into());
        // Keep the fixture's compression, closure, tuning and pad settings.
        let EnclosureArchitecture::Gasket {
            style,
            carrier,
            plate_mode,
            two_piece,
            ..
        } = &mut gasket_doc.mechanical.as_mut().unwrap().architecture
        else {
            panic!("the rectangle fixture is a gasket build");
        };
        *style = GasketStyle::PoronStrip;
        *carrier = GasketCarrier::Plate;
        *plate_mode = PlateMode::Plated;
        *two_piece = Some(two_piece_spec(2.0, None, None));

        let mut cases = vec![("gasket", gasket_doc, gasket_contours.clone())];
        for (name, architecture) in [
            (
                "top-mount",
                EnclosureArchitecture::TopMount {
                    two_piece: two_piece_spec(2.0, None, None),
                },
            ),
            (
                "sandwich",
                EnclosureArchitecture::Sandwich {
                    layers: framed_sandwich_layers(),
                },
            ),
        ] {
            let mut doc = base_doc.clone();
            let mut cfg = configuration("board");
            cfg.architecture = architecture;
            doc.mechanical = Some(cfg);
            cases.push((name, doc, outline.clone()));
        }

        for (name, document, contours) in &cases {
            let assembly = resolve(document, contours);
            assert!(
                !assembly.generation_blocked,
                "{source} on {name} blocked: {:?}",
                assembly.diagnostics
            );
            assert!(
                !assembly
                    .diagnostics
                    .iter()
                    .any(|finding| finding.id.starts_with("mechanical:top-interface-proud")),
                "{source} on {name} must not warn while recessed: {:?}",
                assembly.diagnostics
            );
            let iface = &definition.top_interfaces[0];
            let (bmin, bmax) = points_bounds(&iface.body);
            let aperture = iface.aperture.as_deref().unwrap_or(&iface.body);
            let (amin, amax) = points_bounds(aperture);
            let recess = iface.recess.as_ref().unwrap();

            let plate = body(&assembly, "plate");
            let clearance = document.mechanical.as_ref().unwrap().clearance.max(0.15);
            let (plate_z, plate_top) = body_z_span(plate).unwrap();
            assert_has_cut(
                plate,
                FeatureSemantic::DisplayWindow,
                (
                    DISPLAY_X + bmin.x - clearance,
                    DISPLAY_Y + bmin.y - clearance,
                ),
                (
                    DISPLAY_X + bmax.x + clearance,
                    DISPLAY_Y + bmax.y + clearance,
                ),
                plate_z,
                plate_top - plate_z,
            );

            let top = body_by_role(&assembly, BodyRole::TopCase);
            // B2: framed top shells must bridge real solid roof stock over the display.
            let center = Vec2 {
                x: DISPLAY_X,
                y: DISPLAY_Y,
            };
            let outers_containing = top
                .contours
                .iter()
                .filter(|c| !c.hole && boardstudio_contracts::polygon_contains(&c.points, center))
                .count();
            let holes_containing = top
                .contours
                .iter()
                .filter(|c| c.hole && boardstudio_contracts::polygon_contains(&c.points, center))
                .count();
            assert!(
                outers_containing > holes_containing,
                "{source} on {name}: top shell must have solid roof stock over display (outers={outers_containing}, holes={holes_containing})"
            );
            let (shell_lo, shell_hi) = roof_band(top).unwrap();
            let desired_roof = (recess.depth_mm + 1.0).max(2.0);
            let (roof_lo, roof_hi) = ((shell_hi - desired_roof).max(shell_lo), shell_hi);
            assert_has_cut(
                top,
                FeatureSemantic::DisplayWindow,
                (DISPLAY_X + amin.x, DISPLAY_Y + amin.y),
                (DISPLAY_X + amax.x, DISPLAY_Y + amax.y),
                roof_lo,
                roof_hi - roof_lo,
            );
            let pocket_top = (roof_lo + recess.depth_mm).min(roof_hi - MIN_RECESS_RETENTION_MM);
            assert_has_cut(
                top,
                FeatureSemantic::DisplayWindow,
                (
                    DISPLAY_X + amin.x - recess.ledge_width_mm,
                    DISPLAY_Y + amin.y - recess.ledge_width_mm,
                ),
                (
                    DISPLAY_X + amax.x + recess.ledge_width_mm,
                    DISPLAY_Y + amax.y + recess.ledge_width_mm,
                ),
                roof_lo,
                pocket_top - roof_lo,
            );

            assert_prepares(&assembly);
        }
    }
}

#[test]
fn reset_switch_front_cuts_top_access_hole_and_back_cuts_bottom_pinhole() {
    let definition = catalogue_definition("ceoloide/reset_switch_tht_top");
    assert_eq!(definition.top_interfaces.len(), 1);
    let mut front = part_at("reset-front", &definition.id, 30.0, 35.0);
    front.side = Side::Front;
    let mut back = part_at("reset-back", &definition.id, 70.0, 35.0);
    back.side = Side::Back;
    let mut document = switch_document(vec![front, back], vec![definition.clone()]);
    document.mechanical_auto = true;
    let mut config = configuration("board");
    config.architecture = EnclosureArchitecture::TopMount {
        two_piece: two_piece_spec(2.0, None, None),
    };
    document.mechanical = Some(config);
    let outline = vec![rectangle(0.0, 0.0, 100.0, 70.0)];

    let assembly = resolve(&document, &outline);
    assert!(
        !assembly.generation_blocked,
        "reset resolve blocked: {:?}",
        assembly.diagnostics
    );
    let iface = &definition.top_interfaces[0];
    assert!(iface.recess.is_none());
    let aperture = iface.aperture.as_deref().unwrap_or(&iface.body);
    let (amin, amax) = points_bounds(aperture);

    // Front reset: plate cutout plus an AccessHole window through the top shell.
    let plate = body(&assembly, "plate");
    assert!(
        cuts(plate)
            .iter()
            .any(|cut| cut.semantic == FeatureSemantic::AccessHole
                && cut.min.x < 30.0
                && cut.max.x > 30.0),
        "plate must clear the front reset body"
    );
    assert!(
        cuts(plate).iter().all(|cut| {
            cut.semantic != FeatureSemantic::AccessHole
                || cut.min.x > 50.0
                || cut.max.x < 50.0
                || (cut.min.x < 30.0 && cut.max.x > 30.0)
        }),
        "plate must not clear the back reset body"
    );
    let top = body_by_role(&assembly, BodyRole::TopCase);
    let (shell_lo, shell_hi) = roof_band(top).unwrap();
    let (roof_lo, roof_hi) = ((shell_hi - 2.0).max(shell_lo), shell_hi);
    assert_has_cut(
        top,
        FeatureSemantic::AccessHole,
        (30.0 + amin.x, 35.0 + amin.y),
        (30.0 + amax.x, 35.0 + amax.y),
        roof_lo,
        roof_hi - roof_lo,
    );
    assert!(
        cuts(top)
            .iter()
            .all(|cut| cut.max.x < 50.0 || cut.min.x > 90.0),
        "top shell must not open above the back reset"
    );

    // Back reset: pinhole through the bottom floor, nothing above.
    let bottom = body(&assembly, "bottom");
    let floor_z = bottom.body.z.unwrap();
    assert_has_cut(
        bottom,
        FeatureSemantic::AccessHole,
        (70.0 + amin.x, 35.0 + amin.y),
        (70.0 + amax.x, 35.0 + amax.y),
        floor_z,
        bottom.body.thickness,
    );

    assert_prepares(&assembly);
}

#[test]
fn stacked_pin_header_display_warns_when_proud_of_enclosure() {
    let display_def = catalogue_definition("ceoloide/display_nice_view");
    let iface = &display_def.top_interfaces[0];
    let interface_top = iface.z_bottom + iface.height;
    let outline = vec![rectangle(0.0, 0.0, 100.0, 70.0)];
    let resolve_with =
        |part: Part, extra_parts: Vec<Part>, extra_definitions: Vec<PartDefinition>| {
            let mut parts = vec![part];
            parts.extend(extra_parts);
            let mut definitions = vec![display_def.clone()];
            definitions.extend(extra_definitions);
            let mut document = switch_document(parts, definitions);
            document.mechanical_auto = true;
            let mut config = configuration("board");
            config.architecture = EnclosureArchitecture::TopMount {
                two_piece: two_piece_spec(2.0, None, None),
            };
            document.mechanical = Some(config);
            resolve(&document, &outline)
        };

    // Recessed control: a directly soldered display sits below the bezel.
    let assembly = resolve_with(
        part_at("display", &display_def.id, DISPLAY_X, DISPLAY_Y),
        Vec::new(),
        Vec::new(),
    );
    assert!(
        !assembly.generation_blocked,
        "control blocked: {:?}",
        assembly.diagnostics
    );
    assert!(
        assembly
            .diagnostics
            .iter()
            .all(|finding| !finding.id.starts_with("mechanical:top-interface-proud")),
        "recessed display must not warn: {:?}",
        assembly.diagnostics
    );
    let enclosure_top = assembly
        .case
        .bodies
        .iter()
        .filter_map(body_z_span)
        .map(|(_, top)| top)
        .fold(f64::NEG_INFINITY, f64::max);

    // Stacked offender: pin-header MCU parent plus pin-header display plus
    // Z clearance pushes the display past the bezel + proud limit. The parent
    // is a plain controller with no USB port so the stacked display's own
    // bridge does not trip the USB-bridge block incidental to this fixture.
    let mut mcu = part_at("mcu", "mcu", DISPLAY_X, DISPLAY_Y);
    mcu.set_socket_kind(Some(SocketKind::PinHeader));
    let mut display = part_at("display", &display_def.id, DISPLAY_X, DISPLAY_Y);
    display.set_socket_kind(Some(SocketKind::PinHeader));
    display.set_stacked_on(Some(PartStackSpec {
        parent_part_id: "mcu".into(),
        clearance_z_mm: 2.0,
    }));
    let mcu_def = definition("mcu", "controller", None);
    let stacked = resolve_with(display, vec![mcu], vec![mcu_def]);
    assert!(
        !stacked.generation_blocked,
        "stacked blocked: {:?}",
        stacked.diagnostics
    );
    let expected_base = 5.0 + 4.8 + 2.0 + 5.0;
    assert!(
        expected_base + interface_top > enclosure_top + iface.max_proud_mm,
        "fixture must protrude: {expected_base} + {interface_top} vs {enclosure_top} + {}",
        iface.max_proud_mm
    );
    let warning = stacked
        .diagnostics
        .iter()
        .find(|finding| finding.id == "mechanical:top-interface-proud:display:display-window")
        .expect("stacked display must warn when proud");
    assert_eq!(warning.severity, Severity::Warning);
    assert_eq!(warning.target_ids, vec!["display".to_string()]);
    assert!(
        warning.message.contains("display") && warning.message.contains("mm"),
        "warning must name the part and overshoot: {}",
        warning.message
    );
}

#[test]
fn stacked_socket_chain_is_cycle_safe_and_stays_on_board() {
    let mut first = part_at("first", "mcu", 10.0, 10.0);
    first.set_socket_kind(Some(SocketKind::PinHeader));
    first.set_stacked_on(Some(PartStackSpec {
        parent_part_id: "second".into(),
        clearance_z_mm: 1.0,
    }));
    let mut second = part_at("second", "mcu", 10.0, 10.0);
    second.set_socket_kind(Some(SocketKind::MillMaxLow));
    second.set_stacked_on(Some(PartStackSpec {
        parent_part_id: "first".into(),
        clearance_z_mm: 2.0,
    }));
    let mut off_board = part_at("off-board", "mcu", 10.0, 10.0);
    off_board.set_socket_kind(Some(SocketKind::PinHeader));
    let mut orphan = part_at("orphan", "mcu", 10.0, 10.0);
    orphan.set_stacked_on(Some(PartStackSpec {
        parent_part_id: "off-board".into(),
        clearance_z_mm: 1.0,
    }));
    let document = switch_document(
        vec![first, second, off_board, orphan],
        vec![definition("mcu", "controller", None)],
    );
    // `switch_document` puts every part on the board; drop the off-board
    // parent to prove the lookup stays on the same board.
    let mut document = document;
    document.boards[0].part_ids.retain(|id| id != "off-board");
    let definitions: std::collections::HashMap<&str, &PartDefinition> = document
        .definitions
        .iter()
        .map(|definition| (definition.id.as_str(), definition))
        .collect();
    let part = |id: &str| document.parts.iter().find(|part| part.id == id).unwrap();
    let board_id = &document.boards[0].id;
    for id in ["first", "second", "orphan"] {
        assert!(
            crate::mechanical::clearance::part_z_offset_mm(
                &document,
                board_id,
                part(id),
                &definitions,
            )
            .is_err()
        );
    }
    let mut custom = part_at("custom", "mcu", 10.0, 10.0);
    custom.set_socket_kind(Some(SocketKind::Custom { height_mm: 3.5 }));
    assert!(
        (crate::mechanical::clearance::part_z_offset_mm(
            &document,
            board_id,
            &custom,
            &definitions
        )
        .unwrap()
            - 3.5)
            .abs()
            < 1e-9
    );
}

fn test_iface(id: &str, face: TopInterfaceFace, recess: bool) -> TopInterface {
    TopInterface {
        id: id.into(),
        label: id.into(),
        body: rect_points(-7.0, -5.0, 7.0, 5.0),
        aperture: Some(rect_points(-5.0, -3.0, 5.0, 3.0)),
        z_bottom: 0.0,
        height: 3.0,
        max_proud_mm: 0.5,
        recess: recess.then_some(RecessSpec {
            depth_mm: 1.5,
            ledge_width_mm: 1.0,
        }),
        face,
    }
}

fn iface_definition(id: &str, interfaces: Vec<TopInterface>) -> PartDefinition {
    let mut def = definition(id, "custom", None);
    def.top_interfaces = interfaces;
    def
}

fn plain_bodies() -> Vec<CaseIR> {
    let contours = || vec![rectangle(0.0, 0.0, 100.0, 70.0)];
    vec![
        CaseIR {
            revision: 7,
            body: CaseBody {
                id: "plate".into(),
                name: "plate".into(),
                role: BodyRole::Plate,
                board_id: "board".into(),
                thickness: 1.5,
                z: Some(3.5),
                ..CaseBody::default()
            },
            contours: contours(),
        },
        CaseIR {
            revision: 7,
            body: CaseBody {
                id: "top-case".into(),
                name: "top-case".into(),
                role: BodyRole::TopCase,
                board_id: "board".into(),
                thickness: 3.0,
                z: Some(5.0),
                ..CaseBody::default()
            },
            contours: contours(),
        },
        CaseIR {
            revision: 7,
            body: CaseBody {
                id: "bottom".into(),
                name: "bottom".into(),
                role: BodyRole::BottomCase,
                board_id: "board".into(),
                thickness: 2.0,
                z: Some(-4.0),
                ops: crate::case::grouped_extrude_ops(
                    &contours(),
                    "bottom",
                    "shell-stock",
                    -4.0,
                    7.0,
                )
                .unwrap(),
                ..CaseBody::default()
            },
            contours: contours(),
        },
    ]
}

#[test]
fn face_selects_physical_shell_and_id_or_recess_selects_semantic() {
    let config = configuration("board");
    for (side, face, expect_top) in [
        (Side::Front, TopInterfaceFace::Top, true),
        (Side::Back, TopInterfaceFace::Top, false),
        (Side::Front, TopInterfaceFace::Bottom, false),
        (Side::Back, TopInterfaceFace::Bottom, true),
    ] {
        for (iface_id, recess, semantic) in [
            ("display-x", false, FeatureSemantic::DisplayWindow),
            ("button", false, FeatureSemantic::AccessHole),
            ("button", true, FeatureSemantic::DisplayWindow),
        ] {
            let part = part_full("p", "def", "P1", 50.0, 35.0, 0.0, side.clone());
            let document = switch_document(
                vec![part],
                vec![iface_definition(
                    "def",
                    vec![test_iface(iface_id, face, recess)],
                )],
            );
            let mut bodies = plain_bodies();
            let mut diagnostics = Vec::new();
            apply(&document, &config, &mut bodies, &mut diagnostics);
            assert!(
                diagnostics.is_empty(),
                "side {side:?} face {face:?}: {diagnostics:?}"
            );
            let plate = body_in(&bodies, "plate");
            let top = body_in(&bodies, "top-case");
            let bottom = body_in(&bodies, "bottom");
            if expect_top {
                for (target, min, max, z, h) in [
                    (
                        plate,
                        (50.0 - 7.0 - 0.2, 35.0 - 5.0 - 0.2),
                        (50.0 + 7.0 + 0.2, 35.0 + 5.0 + 0.2),
                        3.5,
                        1.5,
                    ),
                    (
                        top,
                        (50.0 - 5.0, 35.0 - 3.0),
                        (50.0 + 5.0, 35.0 + 3.0),
                        5.0,
                        3.0,
                    ),
                ] {
                    assert_has_cut(target, semantic, min, max, z, h);
                }
                assert!(
                    cuts(bottom).is_empty(),
                    "side {side:?} face {face:?} must not cut the floor"
                );
            } else {
                assert!(
                    cuts(plate).is_empty(),
                    "side {side:?} face {face:?} must not cut the plate"
                );
                assert!(
                    cuts(top).is_empty(),
                    "side {side:?} face {face:?} must not cut the top shell"
                );
                assert_has_cut(
                    bottom,
                    FeatureSemantic::AccessHole,
                    (50.0 - 5.0, 35.0 - 3.0),
                    (50.0 + 5.0, 35.0 + 3.0),
                    -4.0,
                    2.0,
                );
            }
        }
    }
}

#[test]
fn visual_only_parts_and_invalid_interfaces_are_skipped_with_findings() {
    let config = configuration("board");
    let mut visual = part_full("visual", "def", "V1", 50.0, 35.0, 0.0, Side::Front);
    visual.properties = Some(std::collections::BTreeMap::from([(
        "visualOnly".to_string(),
        serde_json::Value::Bool(true),
    )]));
    let document = switch_document(
        vec![visual],
        vec![iface_definition(
            "def",
            vec![test_iface("display-x", TopInterfaceFace::Top, true)],
        )],
    );
    let mut bodies = plain_bodies();
    let mut diagnostics = Vec::new();
    apply(&document, &config, &mut bodies, &mut diagnostics);
    assert!(diagnostics.is_empty());
    assert!(bodies.iter().all(|body| cuts(body).is_empty()));

    let mut broken = test_iface("broken", TopInterfaceFace::Top, false);
    broken.body.clear();
    let document = switch_document(
        vec![part_at("p", "def", 50.0, 35.0)],
        vec![iface_definition("def", vec![broken])],
    );
    let mut bodies = plain_bodies();
    let mut diagnostics = Vec::new();
    apply(&document, &config, &mut bodies, &mut diagnostics);
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(
        diagnostics[0].id,
        "mechanical:top-interface-invalid:p:broken"
    );
    assert_eq!(diagnostics[0].severity, Severity::Warning);
    assert!(bodies.iter().all(|body| cuts(body).is_empty()));
}

#[test]
fn generator_fallback_resolves_live_registry_interfaces() {
    let config = configuration("board");
    let def = definition(
        "disp",
        "custom",
        Some(("ceoloide/display_nice_view", serde_json::json!({}))),
    );
    assert!(def.top_interfaces.is_empty());
    let mut part = part_at("display", "disp", DISPLAY_X, DISPLAY_Y);
    part.generator_parameters = Some(std::collections::BTreeMap::new());
    let document = switch_document(vec![part], vec![def]);
    let mut bodies = plain_bodies();
    let mut diagnostics = Vec::new();
    apply(&document, &config, &mut bodies, &mut diagnostics);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    // Real F-Base numbers through the fallback: body 14x36, aperture
    // 10.8x25.3, recess depth 1.5 / ledge 1.0.
    for (id, min, max, z, h) in [
        (
            "plate",
            (DISPLAY_X - 7.0 - 0.2, DISPLAY_Y - 18.0 - 0.2),
            (DISPLAY_X + 7.0 + 0.2, DISPLAY_Y + 18.0 + 0.2),
            3.5,
            1.5,
        ),
        (
            "top-case",
            (DISPLAY_X - 5.4, DISPLAY_Y - 13.4),
            (DISPLAY_X + 5.4, DISPLAY_Y + 11.9),
            5.0,
            3.0,
        ),
        (
            "top-case",
            (DISPLAY_X - 6.4, DISPLAY_Y - 14.4),
            (DISPLAY_X + 6.4, DISPLAY_Y + 12.9),
            5.0,
            1.5,
        ),
    ] {
        assert_has_cut(
            body_in(&bodies, id),
            FeatureSemantic::DisplayWindow,
            min,
            max,
            z,
            h,
        );
    }
}

#[test]
fn bodies_with_ops_receive_tagged_subtract_prisms() {
    let config = configuration("board");
    let document = switch_document(
        vec![part_at("p", "def", 50.0, 35.0)],
        vec![iface_definition(
            "def",
            vec![test_iface("display-x", TopInterfaceFace::Top, true)],
        )],
    );
    let mut bodies = plain_bodies();
    for body in &mut bodies {
        body.body.ops.push(BodyOp::SubtractPrism {
            id: format!("seed:{}", body.body.id),
            ring: ExactRing::from_polygon(&rect_points(1.0, 1.0, 2.0, 2.0)),
            z_min: 0.0,
            z_max: 1.0,
            semantic: None,
        });
    }
    let mut diagnostics = Vec::new();
    apply(&document, &config, &mut bodies, &mut diagnostics);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    // Plate cutout, window aperture, and recess pocket all land as tagged ops.
    for (id, min, max, z, h) in [
        (
            "plate",
            (50.0 - 7.0 - 0.2, 35.0 - 5.0 - 0.2),
            (50.0 + 7.0 + 0.2, 35.0 + 5.0 + 0.2),
            3.5,
            1.5,
        ),
        (
            "top-case",
            (50.0 - 5.0, 35.0 - 3.0),
            (50.0 + 5.0, 35.0 + 3.0),
            5.0,
            3.0,
        ),
        (
            "top-case",
            (50.0 - 6.0, 35.0 - 4.0),
            (50.0 + 6.0, 35.0 + 4.0),
            5.0,
            1.5,
        ),
    ] {
        assert_has_cut(
            body_in(&bodies, id),
            FeatureSemantic::DisplayWindow,
            min,
            max,
            z,
            h,
        );
    }
    let mut ids = std::collections::HashSet::new();
    for body in &bodies {
        for op in &body.body.ops {
            let id = match op {
                BodyOp::SubtractPrism { id, .. } => id,
                _ => continue,
            };
            assert!(!id.is_empty(), "op ids must not be empty");
            assert!(
                ids.insert((body.body.id.clone(), id.clone())),
                "duplicate op id '{id}' on '{}'",
                body.body.id
            );
        }
    }
    let assembly = CaseAssemblyIR {
        revision: 7,
        bodies,
    };
    crate::case::prepare(&assembly).expect("ops assembly must prepare");
}

#[test]
fn recess_pocket_keeps_retention_lip_on_thin_roofs() {
    let iface = test_iface("display-x", TopInterfaceFace::Top, true);
    assert_eq!(recess_pocket(&iface, 5.0, 8.0), Some((1.0, 6.5)));
    // A 1.0 mm roof keeps a 0.2 mm pocket under the 0.8 mm lip.
    assert_eq!(recess_pocket(&iface, 5.0, 6.0), Some((1.0, 5.2)));
    // A 0.7 mm roof cannot keep the lip: no pocket.
    assert_eq!(recess_pocket(&iface, 5.0, 5.7), None);
    let plain = test_iface("button", TopInterfaceFace::Top, false);
    assert_eq!(recess_pocket(&plain, 5.0, 8.0), None);
}

// Swept USB footprints expose the finished overmold XY + traveled Z so display
// bridges can test overlap: exactly 13.35 mm wide, 7.5 mm deep (1 mm inside +
// 6.5 seating), 0.0..7.5 mm untraveled.
#[test]
fn usb_footprints_sweep_mcu_overmold_with_travel() {
    let config = configuration("board");
    let mcu_def = definition(
        "mcu",
        "controller",
        Some(("ceoloide/mcu_nice_nano", serde_json::json!({}))),
    );
    assert!(mcu_def.port_interfaces.is_empty());
    let document = switch_document(vec![part_at("mcu", "mcu", 50.0, 20.0)], vec![mcu_def]);
    let footprints = usb_relief::usb_footprints(&document, &config);
    assert_eq!(footprints.len(), 1);
    let (part_id, footprint, lo, hi) = &footprints[0];
    assert_eq!(part_id, "mcu");
    assert_eq!(footprint.len(), 4);
    let (min, max) = points_bounds(footprint);
    assert!((max.x - min.x - 13.35).abs() < 0.01, "overmold width");
    assert!(
        (max.y - min.y - 7.5).abs() < 0.01,
        "1 mm inside + 6.5 seating"
    );
    assert!((lo - 0.0).abs() < 1e-9);
    assert!((hi - 7.5).abs() < 1e-9);
    // TRRS-only boards expose no USB footprints.
    let trrs_def = definition(
        "trrs",
        "connector",
        Some(("ceoloide/trrs_pj320a", serde_json::json!({}))),
    );
    let trrs_doc = switch_document(vec![part_at("j", "trrs", 50.0, 20.0)], vec![trrs_def]);
    assert!(usb_relief::usb_footprints(&trrs_doc, &config).is_empty());
}

// Underside USB mirrors below the PCB through the same shared sweep as the
// board ports: a back-side MCU footprint spans -(pcb + 7.5)..-pcb.
#[test]
fn usb_footprints_mirror_underside_mounts_below_the_pcb() {
    let config = configuration("board");
    let mcu_def = definition(
        "mcu",
        "controller",
        Some(("ceoloide/mcu_nice_nano", serde_json::json!({}))),
    );
    let mut back = part_at("mcu", "mcu", 50.0, 20.0);
    back.side = Side::Back;
    let document = switch_document(vec![back], vec![mcu_def]);
    let footprints = usb_relief::usb_footprints(&document, &config);
    assert_eq!(footprints.len(), 1);
    let (_, footprint, lo, hi) = &footprints[0];
    assert_eq!(footprint.len(), 4);
    let (min, max) = points_bounds(footprint);
    assert!((max.x - min.x - 13.35).abs() < 0.01, "underside width");
    assert!((lo - (-config.pcb_thickness - 7.5)).abs() < 1e-9);
    assert!((hi - -config.pcb_thickness).abs() < 1e-9);
}

// Pinned before Batch 3 item 8 extraction: the display-relief footprint must
// stay bit-exact at a nonzero origin + 37 degrees when it shares the board
// aperture datum and oriented rectangle with the port compiler.
#[test]
fn usb_footprint_37deg_nonzero_origin_is_bit_exact() {
    let config = configuration("board");
    let mut mcu_def = definition(
        "mcu",
        "controller",
        Some(("ceoloide/mcu_nice_nano", serde_json::json!({}))),
    );
    mcu_def.port_interfaces = vec![PortInterface {
        id: "usb-c".into(),
        label: "USB-C".into(),
        at: Vec2 { x: 1.1, y: -2.25 },
        out: Vec2 { x: 0.0, y: 1.0 },
        width: 9.0,
        z_bottom: 1.5,
        height: 4.5,
        corner_radius: 1.2,
        max_reach: None,
        cable_access: None,
    }];
    let part = part_full("mcu", "mcu", "mcu", 30.25, 47.6, 37.0, Side::Front);
    let document = switch_document(vec![part], vec![mcu_def]);
    let footprints = usb_relief::usb_footprints(&document, &config);
    assert_eq!(footprints.len(), 1);
    let (_, footprint, lo, hi) = &footprints[0];
    assert_eq!(footprint.len(), 4);
    assert_eq!(footprint[0].x.to_bits(), 0x40433528384f7e1f);
    assert_eq!(footprint[0].y.to_bits(), 0x4048d77e72c6f742);
    assert_eq!(footprint[1].x.to_bits(), 0x4040f36a28ed71c7);
    assert_eq!(footprint[1].y.to_bits(), 0x404bd62f1c7e0192);
    assert_eq!(footprint[2].x.to_bits(), 0x40373d69a3bfe7ce);
    assert_eq!(footprint[2].y.to_bits(), 0x4047d1cd71c01ece);
    assert_eq!(footprint[3].x.to_bits(), 0x403bc0e5c284007e);
    assert_eq!(footprint[3].y.to_bits(), 0x4044d31cc809147e);
    assert_eq!(lo.to_bits(), 0x0);
    assert_eq!(hi.to_bits(), 0x401e000000000000);
}

// A display bridge covering a swept USB footprint blocks with an Error (the
// boot cannot seat under solid roof); a clear bridge stays quiet.
#[test]
fn display_bridge_over_usb_blocks_while_clear_bridge_stays_quiet() {
    fn framed_top_case() -> CaseIR {
        CaseIR {
            revision: 7,
            body: CaseBody {
                id: "top-case".into(),
                name: "top-case".into(),
                role: BodyRole::TopCase,
                board_id: "board".into(),
                thickness: 3.0,
                z: Some(5.0),
                ..CaseBody::default()
            },
            contours: vec![
                rectangle(0.0, 0.0, 100.0, 70.0),
                Contour {
                    points: rect_points(20.0, 20.0, 80.0, 50.0),
                    hole: true,
                },
            ],
        }
    }
    fn framed_bodies() -> Vec<CaseIR> {
        let mut plain = plain_bodies();
        plain[1] = framed_top_case();
        plain
    }
    let display_def = iface_definition(
        "disp",
        vec![test_iface("display-x", TopInterfaceFace::Top, true)],
    );
    let mcu_def = definition(
        "mcu",
        "controller",
        Some(("ceoloide/mcu_nice_nano", serde_json::json!({}))),
    );
    let config = configuration("board");

    // Overlapping: display at (50, 35), MCU at (50, 20) puts its USB footprint
    // (x ~43.3..56.7, y 37..44.5) under the display cover (x 41..59, y 28..42).
    let overlapping = switch_document(
        vec![
            part_at("display", "disp", 50.0, 35.0),
            part_at("mcu", "mcu", 50.0, 20.0),
        ],
        vec![display_def.clone(), mcu_def.clone()],
    );
    let mut bodies = framed_bodies();
    let mut diagnostics = Vec::new();
    apply(&overlapping, &config, &mut bodies, &mut diagnostics);
    let hit = diagnostics
        .iter()
        .find(|finding| finding.id == "mechanical:usb-bridge-overlap:mcu:display")
        .expect("bridge over USB must block");
    assert_eq!(hit.severity, Severity::Error);

    // Clear: MCU far from the display cover emits no USB diagnostic.
    let clear = switch_document(
        vec![
            part_at("display", "disp", 50.0, 35.0),
            part_at("mcu", "mcu", 10.0, 10.0),
        ],
        vec![display_def, mcu_def],
    );
    let mut bodies = framed_bodies();
    let mut diagnostics = Vec::new();
    apply(&clear, &config, &mut bodies, &mut diagnostics);
    assert!(
        diagnostics
            .iter()
            .all(|finding| !finding.id.starts_with("mechanical:usb-bridge-overlap")),
        "clear bridge must stay quiet: {diagnostics:?}"
    );
}
